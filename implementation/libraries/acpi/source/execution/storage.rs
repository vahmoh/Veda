// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Storing results and following references: what every target does with the value it gets.

use crate::bytecode::operation::{Argument, Operation, Signature};
use crate::execution::engine::{ARGUMENTS, LOCALS, is_examining};
use crate::foundation::error::{Error, Result};
use crate::foundation::name::Path;
use crate::foundation::text::Text;
use crate::machine::host::{Direction, Host};
use crate::machine::memory::{CELL_SIZE, Memory, index};
use crate::machine::state::Machine;
use crate::machine::value::{Activity, Block, Slot, Value};

const RESULT: u32 = 0;
const REMAINING_VALUE: u32 = 1;
const REMAINING_TARGET: u32 = 2;
const ANSWER: u32 = 3;

const IMPLIED: u8 = 1;
const REFERENCE_LIMIT: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Storage {
    Converting,
    Overwriting,
    Replacing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Placement {
    Complete,
    Transferred { unit: Value },
    Unread,
    Displaced,
}

impl Machine<'_> {
    #[inline]
    pub(crate) fn conclude(
        &mut self,
        result: Value,
        target: Value,
        storage: Storage,
        host: &mut dyn Host,
    ) -> Result<()> {
        match self.place(result, target, storage, host)? {
            Placement::Complete => self.finish(result),
            placement => self.conclude_later(result, (result, target), placement, host),
        }
    }

    pub(crate) fn conclude_with(
        &mut self,
        result: Value,
        (value, target): (Value, Value),
        storage: Storage,
        host: &mut dyn Host,
    ) -> Result<()> {
        match self.place(value, target, storage, host)? {
            Placement::Complete => self.finish(result),
            placement => self.conclude_later(result, (value, target), placement, host),
        }
    }

    fn conclude_later(
        &mut self,
        result: Value,
        (value, target): (Value, Value),
        placement: Placement,
        host: &mut dyn Host,
    ) -> Result<()> {
        match placement {
            Placement::Transferred { unit } => {
                self.commit_later(result, (Value::Nothing, Value::Nothing), unit, value)
            }
            Placement::Displaced => {
                self.wake_waiters();
                self.finish_reporting(result, Error::UnexpectedType, host)
            }
            _ => {
                self.ensure_capacity_after(ANSWER)?;
                self.await_commitment(result, (value, target));
                self.begin_reading(value)
            }
        }
    }

    pub(crate) fn conclude_pair(
        &mut self,
        (result, target): (Value, Value),
        remaining: (Value, Value),
        host: &mut dyn Host,
    ) -> Result<()> {
        let placement = self.place(result, target, Storage::Converting, host)?;
        if let Placement::Transferred { unit } = placement {
            return self.commit_later(result, remaining, unit, result);
        }
        self.await_commitment(result, remaining);
        self.push(Value::Nothing);
        Ok(())
    }

    fn await_commitment(&mut self, result: Value, (value, target): (Value, Value)) {
        self.truncate(0);
        self.push(result);
        self.push(value);
        self.push(target);
        self.record.activity = Activity::Commitment;
    }

    fn commit_later(
        &mut self,
        result: Value,
        remaining: (Value, Value),
        unit: Value,
        data: Value,
    ) -> Result<()> {
        self.ensure_capacity_after(ANSWER)?;
        self.await_commitment(result, remaining);
        self.begin_transfer(unit, Direction::Write, data)
    }

    pub(crate) fn commit(&mut self, host: &mut dyn Host) -> Result<()> {
        let (result, answer) = (self.operand(RESULT), self.operand(ANSWER));
        let value = self.operand(REMAINING_VALUE);
        let target = self.operand(REMAINING_TARGET);
        let (result, value) = match answer {
            Value::Nothing => (result, value),
            _ if value.is_reference() => (result, answer),
            _ => (answer, value),
        };
        self.conclude_with(result, (value, target), Storage::Converting, host)
    }

    #[inline]
    fn place(
        &mut self,
        source: Value,
        target: Value,
        storage: Storage,
        host: &mut dyn Host,
    ) -> Result<Placement> {
        match (target, source) {
            (Value::Nothing, _) => return Ok(Placement::Complete),
            (_, Value::Uninitialized) => return Err(Error::UninitializedValue),
            (Value::Local { index }, _) => {
                let value = self.memory.own(source)?;
                self.set_variable(LOCALS.wrapping_add(index.into()), value);
            }
            (Value::Argument { index }, _) => {
                let position = ARGUMENTS.wrapping_add(index.into());
                let content = self.variable(position);
                if content.is_place() {
                    return self.place_through_argument(source, content, storage, host);
                }
                let value = self.memory.own(source)?;
                self.set_variable(position, value);
            }
            _ => return self.place_through(source, target, storage, host),
        }
        Ok(Placement::Complete)
    }

    fn place_through_argument(
        &mut self,
        source: Value,
        reference: Value,
        storage: Storage,
        host: &mut dyn Host,
    ) -> Result<Placement> {
        let target = self.final_target(reference)?;
        let storage = if storage == Storage::Converting {
            Storage::Overwriting
        } else {
            storage
        };
        self.place_through(source, target, storage, host)
    }

    pub(crate) fn final_target(&mut self, reference: Value) -> Result<Value> {
        let mut target = reference;
        for _ in 0..REFERENCE_LIMIT {
            self.memory.charge(1);
            match self.follow(target)? {
                Some(next) if next.is_place() => target = next,
                _ => return Ok(target),
            }
        }
        Err(Error::UnexpectedType)
    }

    fn place_through(
        &mut self,
        source: Value,
        reference: Value,
        storage: Storage,
        host: &mut dyn Host,
    ) -> Result<Placement> {
        match reference {
            Value::Debug => host.debug(self.memory.view(source)),
            Value::NodeReference { slot } | Value::Alias { slot } => {
                return self.place_in_node(source, slot, storage);
            }
            Value::LocalReference { block } => {
                let value = self.memory.own(source)?;
                self.memory.set_element(block, 0, value)?;
            }
            Value::ElementReference {
                block,
                index: position,
            } => {
                let value = self.memory.own(source)?;
                self.memory.set_element(block, index(position), value)?;
            }
            Value::ByteReference { .. } if source.is_reference() => {
                return Ok(Placement::Unread);
            }
            Value::ByteReference {
                block,
                index: position,
            } => {
                let [byte, ..] = self.source_bits(source, (0, 0), u8::BITS)?.to_le_bytes();
                let target = self.memory.bytes_mut(block).get_mut(index(position));
                *target.ok_or(Error::IndexOutOfBounds)? = byte;
            }
            _ => return Err(Error::UnexpectedType),
        }
        Ok(Placement::Complete)
    }

    fn place_in_node(&mut self, source: Value, slot: Slot, storage: Storage) -> Result<Placement> {
        let object = self.memory.object(slot);
        if let (Value::Integer { .. }, Value::Integer { .. }) = (object, source) {
            self.memory.set_object(slot, source);
            return Ok(Placement::Complete);
        }
        if source.is_reference() && holds_values(object, storage) {
            return Ok(Placement::Unread);
        }
        match (object, storage) {
            (unit @ Value::FieldUnit { .. }, _) => return Ok(Placement::Transferred { unit }),
            (
                Value::BufferField {
                    block,
                    offset,
                    length,
                    ..
                },
                _,
            ) => {
                self.write_buffer_field(block, offset, length, source)?;
            }
            (Value::Integer { .. }, Storage::Converting)
                if !matches!(source, Value::Definition { .. }) =>
            {
                let value = self.convert_to_integer(source)?;
                self.memory.set_object(slot, Value::Integer { value });
            }
            (Value::String { .. }, Storage::Converting) => {
                let block = self.convert_to_string(source)?;
                let text = self.memory.own(Value::String { block })?;
                self.memory.set_object(slot, text);
            }
            (Value::Buffer { block }, Storage::Converting) => {
                self.update_buffer(slot, block, source)?;
            }
            (Value::Package { .. }, Storage::Converting)
                if !matches!(source, Value::Package { .. }) =>
            {
                return Err(Error::UnexpectedType);
            }
            (_, Storage::Converting | Storage::Overwriting) if !holds_data(object) => {
                return Err(Error::UnexpectedType);
            }
            _ => {
                let value = self.memory.own(self.original(source))?;
                self.memory.set_object(slot, value);
                if !holds_data(object) {
                    return Ok(Placement::Displaced);
                }
            }
        }
        Ok(Placement::Complete)
    }

    fn original(&self, source: Value) -> Value {
        let Value::Alias { slot } = source else {
            return source;
        };
        match self.memory.object(slot) {
            Value::Method {
                flags, start, end, ..
            } => Value::Method {
                flags,
                depth: 0,
                owner: 0,
                start,
                end,
            },
            object => object,
        }
    }

    fn update_buffer(&mut self, slot: Slot, target: Block, source: Value) -> Result<()> {
        let block = self.convert_to_buffer(source)?;
        let capacity = self.memory.length(target);
        if capacity == 0 {
            let buffer = self.memory.own(Value::Buffer { block })?;
            self.memory.set_object(slot, buffer);
            return Ok(());
        }
        let length = self.memory.length(block).min(capacity);
        self.memory.charge(capacity / CELL_SIZE);
        self.memory
            .copy(Memory::start(block), Memory::start(target), length);
        self.memory
            .bytes_mut(target)
            .iter_mut()
            .skip(length)
            .for_each(|byte| *byte = 0);
        Ok(())
    }

    pub(crate) fn referent(&mut self, reference: Value) -> Result<Value> {
        match reference {
            Value::Local { index } => Ok(self.variable(LOCALS.wrapping_add(index.into()))),
            Value::Argument { index } => Ok(self.variable(ARGUMENTS.wrapping_add(index.into()))),
            Value::NodeReference { slot } | Value::Alias { slot } => self.content(slot),
            Value::LocalReference { block } => {
                let content = self.memory.element(block, 0);
                self.element_content(content.unwrap_or(Value::Uninitialized))
            }
            Value::ElementReference {
                block,
                index: position,
            } => {
                let element = self.memory.element(block, index(position));
                self.element_content(element.ok_or(Error::IndexOutOfBounds)?)
            }
            Value::ByteReference {
                block,
                index: position,
            } => {
                let byte = self.memory.bytes(block).get(index(position));
                let byte = byte.ok_or(Error::IndexOutOfBounds)?;
                Ok(Value::Integer {
                    value: (*byte).into(),
                })
            }
            _ => Err(Error::UnexpectedType),
        }
    }

    pub(crate) fn resolve_text(&mut self, scope: Slot, text: Value) -> Result<Slot> {
        let Value::String { block } = text else {
            return Err(Error::UnexpectedType);
        };
        self.memory.charge(self.memory.length(block));
        let text = Text::new(self.memory.bytes(block)).as_str();
        let path = Path::parse(text.ok_or(Error::InvalidText)?)?;
        let mut effort = 0;
        let found = self.memory.resolve(scope, &path, &mut effort);
        self.memory.charge(effort);
        found.ok_or(Error::UndefinedName)
    }

    pub(crate) fn begin_reading(&mut self, reference: Value) -> Result<()> {
        let activity = Activity::Operation(Operation::Dereference);
        self.begin(activity, Signature::default(), self.record.limit)?;
        self.record.stage = IMPLIED;
        self.push(reference);
        Ok(())
    }

    fn read_through(&mut self) -> Result<()> {
        let mut value = self.operand(0);
        for _ in 0..REFERENCE_LIMIT {
            if !value.is_reference() {
                self.pop();
                return self.deliver_content(value);
            }
            self.memory.charge(1);
            value = self.referent(value)?;
        }
        Err(Error::UnexpectedType)
    }

    pub(crate) fn dereference(&mut self) -> Result<()> {
        if self.record.stage == IMPLIED {
            return self.read_through();
        }
        let mut reference = self.operand(0);
        if matches!(reference, Value::String { .. }) {
            reference = Value::NodeReference {
                slot: self.resolve_text(self.registers.scope, reference)?,
            };
        }
        let parent = self.parent_record();
        let expects_location = matches!(
            parent.signature.first(),
            Some(Argument::Object | Argument::SuperName | Argument::Target)
        );
        if !expects_location || is_examining(parent.activity) {
            match self.referent(reference) {
                Err(Error::UninitializedValue) if expects_location => {}
                content => {
                    let content = content?;
                    self.pop();
                    return self.deliver_content(content);
                }
            }
        }
        let content = match reference {
            Value::ElementReference {
                block,
                index: position,
            } => self.memory.element(block, index(position)),
            Value::LocalReference { block } => self.memory.element(block, 0),
            _ => None,
        };
        self.finish(match content {
            Some(inner) if inner.is_place() || matches!(inner, Value::Alias { .. }) => inner,
            _ => reference,
        })
    }

    pub(crate) fn resolve_late(&mut self, scope: Slot, position: u32) -> Result<Slot> {
        let mut effort = 0;
        let found = self.memory.resolve_at(scope, position, &mut effort);
        self.memory.charge(effort);
        found.ok_or(Error::UndefinedName)
    }

    fn follow(&mut self, reference: Value) -> Result<Option<Value>> {
        let followed = match reference {
            Value::Local { index } => self.variable(LOCALS.wrapping_add(index.into())),
            Value::Argument { index } => self.variable(ARGUMENTS.wrapping_add(index.into())),
            Value::NodeReference { slot } | Value::Alias { slot } => self.memory.object(slot),
            Value::LocalReference { block } => {
                let content = self.memory.element(block, 0);
                content.unwrap_or(Value::Uninitialized)
            }
            Value::ElementReference {
                block,
                index: position,
            } => {
                let element = self.memory.element(block, index(position));
                element.ok_or(Error::IndexOutOfBounds)?
            }
            Value::UnresolvedName { slot, position } => Value::Alias {
                slot: self.resolve_late(slot, position)?,
            },
            Value::Nothing => return Err(Error::UndefinedName),
            _ => return Ok(None),
        };
        Ok(Some(followed))
    }

    pub(crate) fn examine(&mut self, location: Value) -> Result<Value> {
        let mut value = location;
        for _ in 0..REFERENCE_LIMIT {
            self.memory.charge(1);
            let Some(next) = self.follow(value)? else {
                return Ok(value);
            };
            value = next;
        }
        Ok(Value::Uninitialized)
    }

    pub(crate) fn named(&mut self, location: Value) -> Result<Slot> {
        let mut value = location;
        for _ in 0..REFERENCE_LIMIT {
            self.memory.charge(1);
            let next = self.follow(value)?.ok_or(Error::UnexpectedType)?;
            if let Value::NodeReference { slot } | Value::Alias { slot } = value
                && !matches!(next, Value::NodeReference { .. } | Value::Alias { .. })
            {
                return Ok(slot);
            }
            value = next;
        }
        Err(Error::UnexpectedType)
    }

    pub(crate) fn take_reference(&mut self) -> Result<()> {
        let reference = self.reference(self.operand(0))?;
        self.finish(reference)
    }

    pub(crate) fn take_reference_if_present(&mut self, host: &mut dyn Host) -> Result<()> {
        if self.operand(0) == Value::Nothing {
            return self.finish(Value::Integer { value: 0 });
        }
        let reference = self.reference(self.operand(0))?;
        let is_present = Value::Integer {
            value: self.integer_mask,
        };
        let placement = (reference, self.operand(1));
        self.conclude_with(is_present, placement, Storage::Replacing, host)
    }

    fn reference(&mut self, location: Value) -> Result<Value> {
        match location {
            Value::Local { index } => self.box_variable(LOCALS.wrapping_add(index.into())),
            Value::Argument { index } => self.box_variable(ARGUMENTS.wrapping_add(index.into())),
            Value::Nothing => Err(Error::UndefinedName),
            _ => Ok(location),
        }
    }

    fn box_variable(&mut self, position: u32) -> Result<Value> {
        let cell = self.variable_cell(position);
        let content = self.memory.value(cell);
        if let Value::Boxed { block } = content {
            return Ok(Value::LocalReference { block });
        }
        let block = self.memory.allocate_values(1)?;
        self.memory.set_element(block, 0, content)?;
        self.memory.set_value(cell, Value::Boxed { block });
        Ok(Value::LocalReference { block })
    }
}

const fn holds_data(object: Value) -> bool {
    !matches!(
        object,
        Value::Device
            | Value::Event { .. }
            | Value::Method { .. }
            | Value::Mutex { .. }
            | Value::Region { .. }
            | Value::PowerResource { .. }
            | Value::Processor { .. }
            | Value::ThermalZone
            | Value::InterfaceQuery
    )
}

const fn holds_values(object: Value, storage: Storage) -> bool {
    match object {
        Value::FieldUnit { .. } | Value::BufferField { .. } => true,
        Value::Integer { .. }
        | Value::String { .. }
        | Value::Buffer { .. }
        | Value::Package { .. } => !matches!(storage, Storage::Replacing),
        _ => false,
    }
}
