// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Field access: a resumable sequence of single, naturally sized register accesses.

use crate::bytecode::attribute::{AccessAttribute, AccessType, UpdateRule};
use crate::bytecode::operation::Signature;
use crate::execution::region::Region;
use crate::foundation::bits::bits;
use crate::foundation::error::{Error, Result};
use crate::foundation::platform::Width;
use crate::foundation::slice::padded;
use crate::machine::host::{Direction, Host};
use crate::machine::memory::{Memory, index, offset};
use crate::machine::state::Machine;
use crate::machine::value::{Activity, Block, Value};

const UNIT: u32 = 0;
const DATA: u32 = 1;
const CURSOR: u32 = 2;
const DATUM: u32 = 3;
const PIECE: u32 = 4;
const ANSWER: u32 = 5;

const PREPARE: u8 = 0;
const SELECT: u8 = 1;
const READ: u8 = 2;
const MERGE: u8 = 3;
const RESELECT: u8 = 4;
const WRITE: u8 = 5;
const ADVANCE: u8 = 6;
const EXCHANGE: u8 = 7;

const READING: u32 = 0;
const WRITING: u32 = 1;

const GROUP_VALUES: usize = 6;
const CHUNK: u32 = 64;

bits! {
    pub(crate) struct Access: u32 {
        kind: AccessType = 0..=3,
        is_locked: bool = 4,
        update: UpdateRule = 5..=6,
        attribute: AccessAttribute = 8..=15,
        length: u8 = 16..=23,
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Group {
    pub(crate) access: Access,
    pub(crate) target: Value,
    pub(crate) register: Value,
    pub(crate) bank: u64,
    pub(crate) connection: Value,
    pub(crate) start: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Field {
    pub(crate) group: Group,
    pub(crate) region: Option<Region>,
    pub(crate) offset: u32,
    pub(crate) length: u32,
}

#[derive(Clone, Copy, Debug)]
struct Span {
    shift: u32,
    count: u32,
    done: u32,
    is_last: bool,
}

impl Group {
    const fn selector(&self, displacement: u64) -> Option<(Value, u32, u64)> {
        match (self.target, self.register) {
            (unit @ Value::FieldUnit { length, .. }, _) => Some((unit, length, displacement)),
            (_, unit @ Value::FieldUnit { length, .. }) => Some((unit, length, self.bank)),
            _ => None,
        }
    }
}

impl Memory<'_> {
    pub(crate) fn allocate_group(&mut self) -> Result<Block> {
        self.allocate_values(GROUP_VALUES)
    }

    pub(crate) fn group(&self, block: Block) -> Group {
        let [access, target, register, bank, connection, start] = self.elements(block);
        let narrow = |value: Value| u32::try_from(value.number()).unwrap_or_default();
        Group {
            access: Access::from_bits(narrow(access)),
            target,
            register,
            bank: bank.number(),
            connection,
            start: narrow(start),
        }
    }

    pub(crate) fn set_group(&mut self, block: Block, group: &Group) {
        let access = group.access.to_bits().unwrap_or_default();
        let values = [
            Value::Integer {
                value: access.into(),
            },
            group.target,
            group.register,
            Value::Integer { value: group.bank },
            group.connection,
            Value::Integer {
                value: group.start.into(),
            },
        ];
        for (position, value) in values.into_iter().enumerate() {
            self.set_element(block, position, value).unwrap_or_default();
        }
    }
}

impl Machine<'_> {
    pub(crate) fn begin_transfer(
        &mut self,
        unit: Value,
        direction: Direction,
        data: Value,
    ) -> Result<()> {
        self.begin(Activity::Transfer, Signature::default(), self.record.limit)?;
        self.record.start = if direction == Direction::Write {
            WRITING
        } else {
            READING
        };
        self.push(unit);
        self.push(data);
        Ok(())
    }

    pub(crate) fn transfer(&mut self, host: &mut dyn Host) -> Result<()> {
        let Value::FieldUnit {
            group,
            offset,
            length,
        } = self.operand(UNIT)
        else {
            return Err(Error::UnexpectedType);
        };
        let group = self.memory.group(group);
        let region = if let Value::Region { block } = group.target {
            Some(self.memory.region(block))
        } else {
            None
        };
        let field = &Field {
            group,
            region,
            offset,
            length,
        };
        if self.record.stage == PREPARE && !self.prepare(field, host)? {
            return Ok(());
        }
        loop {
            match self.record.stage {
                SELECT | RESELECT => {
                    self.record.stage = self.record.stage.wrapping_add(1);
                    if self.select(field)? {
                        return Ok(());
                    }
                }
                READ => return self.read_unit(field, host),
                MERGE => {
                    let limit = self.record.limit;
                    let value = self.source_bits(self.operand(ANSWER), (0, 0), limit)?;
                    return self.merge(field, value, host);
                }
                WRITE => return self.write_unit(field, host),
                EXCHANGE => {
                    let source = (self.record.start == WRITING).then_some(self.operand(DATA));
                    let answer = self.exchange(field, source, host)?;
                    return self.finish_transfer(field, answer, host);
                }
                _ => return self.advance_unit(field, host),
            }
        }
    }

    fn prepare(&mut self, field: &Field, host: &mut dyn Host) -> Result<bool> {
        let is_searched = self.operand_count() > CURSOR;
        self.truncate(CURSOR);
        let is_writing = self.record.start == WRITING;
        if field.length == 0 {
            self.finish(if is_writing {
                Value::Nothing
            } else {
                Value::Integer { value: 0 }
            })?;
            return Ok(false);
        }
        let region = field.region.as_ref();
        if region.is_some_and(|region| region.needs_route(is_searched)) {
            self.begin_function_search(field.group.target)?;
            return Ok(false);
        }
        let is_exchanged = region.is_some_and(Region::is_exchanged);
        let data = match self.operand(DATA) {
            data if is_exchanged => data,
            _ if !is_writing => self.allocate_answer(field.length, false)?,
            Value::Buffer { block } | Value::String { block } if self.memory.length(block) == 0 => {
                self.finish(Value::Nothing)?;
                return Ok(false);
            }
            data @ (Value::Buffer { .. } | Value::String { .. }) => data,
            data => Value::Integer {
                value: self.convert_to_integer(data)?,
            },
        };
        if !is_exchanged {
            self.record.limit = unit_width(field);
            self.check_extent(field)?;
        }
        let is_locked = field.group.access.is_locked;
        if is_locked {
            self.acquire_global_lock(host)?;
        }
        if is_exchanged {
            self.record.stage = EXCHANGE;
        } else {
            self.set_operand(DATA, data);
            self.push(self.first_unit(field));
            self.push(Value::Integer { value: 0 });
            self.push(Value::Position { position: 0 });
            self.begin_unit(field);
        }
        Ok(!is_locked)
    }

    fn check_extent(&self, field: &Field) -> Result<()> {
        let width = self.record.limit;
        let end = u64::from(field.offset).wrapping_add(field.length.into());
        let last = end.wrapping_sub(1).checked_div(width.into());
        let displacement = last.unwrap_or_default().wrapping_mul((width / 8).into());
        if let Some((_, length, value)) = field.group.selector(displacement)
            && value > low_mask(length)
        {
            return Err(Error::ValueOutOfRange);
        }
        if let Some(region) = &field.region {
            region.location(displacement, Width::covering(width))?;
        }
        Ok(())
    }

    fn first_unit(&self, field: &Field) -> Value {
        let position = field.offset.checked_div(self.record.limit);
        Value::Position {
            position: position.unwrap_or_default(),
        }
    }

    fn allocate_answer(&mut self, length: u32, is_slice: bool) -> Result<Value> {
        if !is_slice && index(length) <= self.integer_width().saturating_mul(8) {
            return Ok(Value::Integer { value: 0 });
        }
        let block = self.memory.allocate_bytes(index(length.div_ceil(8)))?;
        Ok(Value::Buffer { block })
    }

    fn span(&self, field: &Field) -> Span {
        let width = self.record.limit;
        let cursor = self.position_operand(CURSOR);
        let start = u64::from(cursor).wrapping_mul(width.into());
        let end = start.wrapping_add(width.into());
        let first = u64::from(field.offset);
        let last = first.wrapping_add(field.length.into());
        let (low, high) = (start.max(first), end.min(last));
        let narrow = |bits: u64| u32::try_from(bits).unwrap_or_default();
        Span {
            shift: narrow(low.saturating_sub(start)),
            count: narrow(high.saturating_sub(low)),
            done: narrow(low.saturating_sub(first)),
            is_last: end >= last,
        }
    }

    fn begin_unit(&mut self, field: &Field) {
        self.record.stage = SELECT;
        if self.record.start == READING {
            return;
        }
        let span = self.span(field);
        let background = match field.group.access.update {
            _ if span.count == self.record.limit => 0,
            UpdateRule::WriteAsOnes => u64::MAX,
            UpdateRule::WriteAsZeros => 0,
            _ => return,
        };
        self.compose(&span, background);
    }

    fn compose(&mut self, span: &Span, background: u64) {
        let start = (self.position_operand(PIECE), span.done);
        let bits = self.source_bits(self.operand(DATA), start, span.count);
        let bits = bits.unwrap_or_default();
        let mask = low_mask(span.count).wrapping_shl(span.shift);
        let value = (background & !mask) | (bits.wrapping_shl(span.shift) & mask);
        self.set_operand(
            DATUM,
            Value::Integer {
                value: value & low_mask(self.record.limit),
            },
        );
        self.record.stage = RESELECT;
    }

    fn select(&mut self, field: &Field) -> Result<bool> {
        let Some((register, _, value)) = field.group.selector(self.displacement()) else {
            return Ok(false);
        };
        self.begin_nested(register, Direction::Write, Value::Integer { value })?;
        Ok(true)
    }

    fn begin_nested(&mut self, register: Value, direction: Direction, data: Value) -> Result<()> {
        self.truncate(ANSWER);
        self.begin_transfer(register, direction, data)
    }

    fn displacement(&self) -> u64 {
        let cursor = self.position_operand(CURSOR);
        u64::from(cursor).wrapping_mul(u64::from(self.record.limit / 8))
    }

    fn read_unit(&mut self, field: &Field, host: &mut dyn Host) -> Result<()> {
        let Some(region) = &field.region else {
            self.record.stage = MERGE;
            return self.begin_nested(field.group.register, Direction::Read, Value::Nothing);
        };
        let width = Width::covering(self.record.limit);
        let location = region.location(self.displacement(), width)?;
        let value = if region.is_severed() {
            u64::MAX
        } else {
            host.read(location, width)?
        };
        self.merge(field, value, host)
    }

    fn merge(&mut self, field: &Field, value: u64, host: &mut dyn Host) -> Result<()> {
        let span = self.span(field);
        if self.record.start == WRITING {
            self.compose(&span, value);
            return Ok(());
        }
        let bits = value.wrapping_shr(span.shift) & low_mask(span.count);
        match self.operand(DATA) {
            Value::Buffer { block } => {
                write_bits(
                    self.memory.bytes_mut(block),
                    index(span.done),
                    span.count,
                    bits,
                );
            }
            Value::Integer { value } => {
                self.set_operand(
                    DATA,
                    Value::Integer {
                        value: value | bits.wrapping_shl(span.done),
                    },
                );
            }
            _ => return Err(Error::UnexpectedType),
        }
        self.advance_unit(field, host)
    }

    fn write_unit(&mut self, field: &Field, host: &mut dyn Host) -> Result<()> {
        let datum = self.operand(DATUM);
        let Some(region) = &field.region else {
            self.record.stage = ADVANCE;
            return self.begin_nested(field.group.register, Direction::Write, datum);
        };
        let width = Width::covering(self.record.limit);
        let location = region.location(self.displacement(), width)?;
        if !region.is_severed() {
            host.write(location, width, datum.number())?;
        }
        self.advance_unit(field, host)
    }

    fn advance_unit(&mut self, field: &Field, host: &mut dyn Host) -> Result<()> {
        if !self.span(field).is_last {
            let position = self.position_operand(CURSOR).wrapping_add(1);
            self.set_operand(CURSOR, Value::Position { position });
        } else if self.record.start == READING {
            return self.finish_transfer(field, self.operand(DATA), host);
        } else if let Some(position) = self.next_piece(field.length) {
            self.set_operand(PIECE, Value::Position { position });
            self.set_operand(CURSOR, self.first_unit(field));
        } else {
            return self.finish_transfer(field, Value::Nothing, host);
        }
        self.begin_unit(field);
        Ok(())
    }

    fn next_piece(&self, length: u32) -> Option<u32> {
        let (Value::Buffer { block } | Value::String { block }) = self.operand(DATA) else {
            return None;
        };
        let piece = self
            .position_operand(PIECE)
            .checked_add(length.div_ceil(8))?;
        (index(piece) < self.memory.length(block)).then_some(piece)
    }

    fn finish_transfer(&mut self, field: &Field, answer: Value, host: &mut dyn Host) -> Result<()> {
        if field.group.access.is_locked {
            self.release_global_lock(host);
        }
        self.finish(answer)
    }

    pub(crate) fn abandon_transfer(&mut self, host: &mut dyn Host) {
        if let Value::FieldUnit { group, .. } = self.operand(UNIT)
            && self.memory.group(group).access.is_locked
        {
            self.release_global_lock(host);
        }
    }

    pub(crate) fn source_bits(
        &mut self,
        source: Value,
        (start, position): (u32, u32),
        count: u32,
    ) -> Result<u64> {
        if let Value::Buffer { block } | Value::String { block } = source {
            let bytes = self.memory.bytes(block).get(index(start)..);
            return Ok(read_bits(bytes.unwrap_or_default(), index(position), count));
        }
        let value = self.convert_to_integer(source)?.checked_shr(position);
        Ok(value.unwrap_or_default() & low_mask(count))
    }

    pub(crate) fn read_buffer_field(
        &mut self,
        block: Block,
        (start, length): (u32, u32),
        is_slice: bool,
    ) -> Result<Value> {
        let answer = self.allocate_answer(length, is_slice)?;
        let Value::Buffer { block: target } = answer else {
            return Ok(Value::Integer {
                value: read_bits(self.memory.bytes(block), index(start), length),
            });
        };
        let mut done = 0;
        while done < length {
            let count = length.wrapping_sub(done).min(CHUNK);
            let bits = read_bits(
                self.memory.bytes(block),
                index(start.wrapping_add(done)),
                count,
            );
            write_bits(self.memory.bytes_mut(target), index(done), count, bits);
            done = done.wrapping_add(count);
        }
        Ok(answer)
    }

    pub(crate) fn write_buffer_field(
        &mut self,
        block: Block,
        start: u32,
        length: u32,
        source: Value,
    ) -> Result<()> {
        self.memory.charge(index(length / CHUNK));
        let mut done = 0;
        while done < length {
            let count = length.wrapping_sub(done).min(CHUNK);
            let bits = self.source_bits(source, (0, done), count)?;
            write_bits(
                self.memory.bytes_mut(block),
                index(start.wrapping_add(done)),
                count,
                bits,
            );
            done = done.wrapping_add(count);
        }
        Ok(())
    }
}

fn unit_width(field: &Field) -> u32 {
    let region = field.region.as_ref();
    let maximum = match (region, field.group.register) {
        (Some(region), _) => region.widest_access(),
        (None, Value::FieldUnit { length, .. }) => Width::covering(length),
        _ => Width::QuadWord,
    };
    let requested = match (field.group.access.kind, region) {
        (AccessType::Byte | AccessType::Buffer | AccessType::Unknown(_), _) => Width::Byte,
        (AccessType::Word, _) => Width::Word,
        (AccessType::DoubleWord, _) => Width::DoubleWord,
        (AccessType::QuadWord, _) => Width::QuadWord,
        (AccessType::Any, Some(region)) => natural_width(field, region.length, maximum),
        (AccessType::Any, None) => maximum,
    };
    requested.min(maximum).bits()
}

fn natural_width(field: &Field, size: u64, maximum: Width) -> Width {
    let available = size.saturating_mul(8);
    let offset = field.offset;
    let end = offset.saturating_add(field.length);
    let widths = [Width::Byte, Width::Word, Width::DoubleWord, Width::QuadWord];
    let covers = |width: &&Width| {
        let mask = width.bits().wrapping_sub(1);
        let is_single = offset & !mask == end.wrapping_sub(1) & !mask;
        is_single && **width <= maximum && u64::from(offset | mask) < available
    };
    let divides = |width: &&Width| (offset | end) & width.bits().wrapping_sub(1) == 0;
    let single = widths.iter().find(covers);
    single
        .or_else(|| widths.iter().rfind(divides))
        .copied()
        .unwrap_or(Width::Byte)
}

const fn low_mask(count: u32) -> u64 {
    match u64::MAX.checked_shl(count) {
        Some(beyond) => !beyond,
        None => u64::MAX,
    }
}

fn window(bytes: &[u8], start: usize) -> u128 {
    u128::from_le_bytes(padded(bytes.get(start..).unwrap_or_default()))
}

pub(crate) fn read_bits(bytes: &[u8], position: usize, count: u32) -> u64 {
    let bits = window(bytes, position / 8).wrapping_shr(offset(position % 8));
    u64::try_from(bits & u128::from(low_mask(count))).unwrap_or_default()
}

pub(crate) fn write_bits(bytes: &mut [u8], position: usize, count: u32, value: u64) {
    let shift = offset(position % 8);
    let mask = u128::from(low_mask(count)).wrapping_shl(shift);
    let merged =
        (window(bytes, position / 8) & !mask) | (u128::from(value).wrapping_shl(shift) & mask);
    let touched = index(shift.wrapping_add(count).div_ceil(8));
    let target = bytes.iter_mut().skip(position / 8).take(touched);
    for (target, source) in target.zip(merged.to_le_bytes()) {
        *target = source;
    }
}
