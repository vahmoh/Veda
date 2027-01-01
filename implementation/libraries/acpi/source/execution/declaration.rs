// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Declarations: every operation that adds a node to the namespace or opens a scope inside it.

use core::ops::Range;

use crate::bytecode::attribute::FieldFlags;
use crate::bytecode::field::FieldEntry;
use crate::bytecode::operation::Operation;
use crate::execution::engine::{HEAD, OWNER};
use crate::execution::field::{Access, Group};
use crate::execution::region::Region;
use crate::foundation::address::AddressSpace;
use crate::foundation::error::{Error, Result};
use crate::foundation::name::Segment;
use crate::foundation::text::Text;
use crate::machine::host::{Host, TableQuery};
use crate::machine::memory::{Link, index, offset};
use crate::machine::state::Machine;
use crate::machine::value::{Activity, Slot, Value};

const GROUP: u32 = 0;
const CURSOR: u32 = 1;
const TABLE_ADDRESS: u32 = 4;
const TABLE_LENGTH: u32 = 5;

const OLDEST_AGE: u32 = u32::MAX / 2;
const HIGHEST_LEVEL: u8 = 0x0F;
const BITS_PER_BYTE: u64 = 8;

impl Machine<'_> {
    pub(crate) fn declare_object(
        &mut self,
        operation: Operation,
        host: &mut dyn Host,
    ) -> Result<()> {
        match operation {
            Operation::Alias => {
                let slot = self.resolve(0)?;
                self.declare(1, Value::Alias { slot })?;
            }
            Operation::Name => {
                let value = self.memory.own(self.operand(1))?;
                self.declare(0, value)?;
            }
            Operation::Event => {
                let block = self.memory.allocate_values(1)?;
                self.declare(0, Value::Event { block })?;
            }
            Operation::Mutex => {
                let [level, ..] = self.integer(1)?.to_le_bytes();
                let block = self.memory.allocate_mutex(level & HIGHEST_LEVEL)?;
                self.declare(0, Value::Mutex { block })?;
            }
            Operation::CreateBitField => self.declare_number(1, 1)?,
            Operation::CreateByteField => self.declare_number(8, 8)?,
            Operation::CreateWordField => self.declare_number(8, 16)?,
            Operation::CreateDoubleWordField => self.declare_number(8, 32)?,
            Operation::CreateQuadWordField => self.declare_number(8, 64)?,
            Operation::CreateField => {
                let length = self.integer(2)?;
                self.declare_buffer_field(3, (1, length), true)?;
                if length == 0 {
                    return self.finish_reporting(Value::Nothing, Error::ValueOutOfRange, host);
                }
            }
            Operation::OperationRegion if self.record.stage == 0 => {
                let [space, ..] = self.integer(1)?.to_le_bytes();
                let (address, length) = (self.integer(2)?, self.integer(3)?);
                self.ensure_capacity_after(self.operand_count())?;
                let region = self.declare_region(space.into(), address, length)?;
                if let Some(handler) = self.listener(region, space.into()) {
                    self.record.stage = 1;
                    return self.introduce_region(handler, space.into());
                }
            }
            Operation::OperationRegion => {}
            Operation::DataTableRegion if self.record.stage == 0 => {
                return self.find_table_region(host);
            }
            Operation::DataTableRegion => {
                let (address, length) = (self.integer(TABLE_ADDRESS)?, self.integer(TABLE_LENGTH)?);
                self.declare_region(AddressSpace::SystemMemory, address, length)?;
            }
            _ => return Err(Error::InvalidInstruction),
        }
        self.finish(Value::Nothing)
    }

    pub(crate) fn declare(&mut self, operand: u32, value: Value) -> Result<Slot> {
        let mut effort = 0;
        let place = self.memory.resolve_parent(
            self.registers.scope,
            &self.operand_path(operand)?,
            &mut effort,
        );
        self.memory.charge(effort);
        let (parent, segment) = place?;
        self.declare_at(parent, segment, value)
    }

    fn declare_at(&mut self, parent: Slot, segment: Segment, value: Value) -> Result<Slot> {
        let mut effort = 0;
        let existing = self.memory.child(parent, segment, &mut effort);
        self.memory.charge(effort);
        if let Some(existing) = existing
            && !self.may_hide(existing)?
        {
            return Err(Error::DuplicateName);
        }
        let slot = self.memory.create(parent, segment, value)?;
        self.adopt(slot);
        Ok(slot)
    }

    fn may_hide(&mut self, existing: Slot) -> Result<bool> {
        if !self.memory.is_temporary(existing) {
            return Ok(false);
        }
        if self.memory.link(existing, Link::Owner) != self.control.identity {
            return Err(self.wait_indefinitely());
        }
        let identity = self.memory.link(existing, Link::Identity);
        Ok(match self.memory.value(self.variable_cell(OWNER)) {
            Value::Owner { since, .. } => since.wrapping_sub(identity) <= OLDEST_AGE,
            _ => false,
        })
    }

    fn adopt(&mut self, slot: Slot) {
        if let Value::Definition { block } = self.memory.value(self.variable_cell(HEAD)) {
            self.memory.assign_to_definition(slot, block);
            return;
        }
        let cell = self.variable_cell(OWNER);
        if let Value::Owner { first, since } = self.memory.value(cell) {
            self.memory
                .assign_to_task(slot, first, self.control.identity);
            let owner = Value::Owner { first: slot, since };
            self.memory.set_value(cell, owner);
        }
    }

    pub(crate) fn declare_method(&mut self) -> Result<()> {
        let [flags, ..] = self.integer(1)?.to_le_bytes();
        let (start, end) = (self.registers.position, self.record.limit);
        self.declare(
            0,
            Value::Method {
                flags,
                depth: 0,
                owner: 0,
                start,
                end,
            },
        )?;
        self.registers.position = end;
        self.finish(Value::Nothing)
    }

    pub(crate) fn open_scope(&mut self, operation: Operation) -> Result<()> {
        let scope = match operation {
            Operation::Scope => self.resolve(0)?,
            Operation::Device => self.declare(0, Value::Device)?,
            Operation::ThermalZone => self.declare(0, Value::ThermalZone)?,
            Operation::PowerResource => {
                let [level, ..] = self.integer(1)?.to_le_bytes();
                let [low, high, ..] = self.integer(2)?.to_le_bytes();
                self.declare(
                    0,
                    Value::PowerResource {
                        level,
                        order: u16::from_le_bytes([low, high]),
                    },
                )?
            }
            Operation::Processor => {
                let [identifier, ..] = self.integer(1)?.to_le_bytes();
                let address = u32::try_from(self.integer(2)?).unwrap_or(u32::MAX);
                let [length, ..] = self.integer(3)?.to_le_bytes();
                self.declare(
                    0,
                    Value::Processor {
                        identifier,
                        length: length.into(),
                        address,
                    },
                )?
            }
            _ => return Err(Error::InvalidInstruction),
        };
        self.truncate(0);
        self.push(Value::Alias {
            slot: self.registers.scope,
        });
        self.registers.scope = scope;
        Ok(())
    }

    pub(crate) fn close_scope(&mut self) {
        if let Activity::Operation(operation) = self.record.activity
            && is_scope(operation)
        {
            self.registers.scope = self.slot_operand(0);
        }
    }

    fn declare_number(&mut self, unit: u64, length: u64) -> Result<()> {
        self.declare_buffer_field(2, (unit, length), false)
    }

    fn declare_buffer_field(
        &mut self,
        name: u32,
        (unit, length): (u64, u64),
        is_slice: bool,
    ) -> Result<()> {
        let Value::Buffer { block } = self.operand(0) else {
            return Err(Error::UnexpectedType);
        };
        let start = self
            .integer(1)?
            .checked_mul(unit)
            .ok_or(Error::IndexOutOfBounds)?;
        let end = start.checked_add(length).ok_or(Error::IndexOutOfBounds)?;
        let available = u64::from(offset(self.memory.length(block))).saturating_mul(BITS_PER_BYTE);
        if end > available.min(u32::MAX.into()) {
            return Err(Error::IndexOutOfBounds);
        }
        let offset = u32::try_from(start).map_err(|_| Error::IndexOutOfBounds)?;
        let length = u32::try_from(length).map_err(|_| Error::IndexOutOfBounds)?;
        self.declare(
            name,
            Value::BufferField {
                is_slice,
                block,
                offset,
                length,
            },
        )?;
        Ok(())
    }

    fn declare_region(&mut self, space: AddressSpace, address: u64, length: u64) -> Result<Slot> {
        let block = self.memory.allocate_region()?;
        let node = self.declare(0, Value::Region { block })?;
        self.memory.set_region(
            block,
            &Region {
                space,
                address,
                length,
                node,
                route: None,
            },
        );
        Ok(node)
    }

    fn find_table_region(&mut self, host: &mut dyn Host) -> Result<()> {
        self.settle_texts(1..4)?;
        let query = TableQuery {
            signature: self.text(1),
            manufacturer: self.text(2),
            product: self.text(3),
        };
        let table = host.find_table(query).ok_or(Error::UndefinedName)?;
        self.push(Value::Integer {
            value: table.address,
        });
        self.push(Value::Integer {
            value: table.length.into(),
        });
        self.record.stage = 1;
        Ok(())
    }

    pub(crate) fn settle_texts(&mut self, operands: Range<u32>) -> Result<()> {
        for operand in operands {
            let value = self.operand(operand);
            if !matches!(value, Value::Integer { value: 0 }) {
                let block = self.convert_to_string(value)?;
                self.set_operand(operand, Value::String { block });
            }
        }
        Ok(())
    }

    pub(crate) fn text(&self, operand: u32) -> Text<'_> {
        if let Value::String { block } = self.operand(operand) {
            Text::new(self.memory.bytes(block))
        } else {
            Text::default()
        }
    }

    pub(crate) fn continue_fields(&mut self, host: &mut dyn Host) -> Result<()> {
        if self.record.stage == 0 {
            return self.open_listing();
        }
        if self.registers.position >= self.record.limit {
            return self.finish(Value::Nothing);
        }
        self.record.start = self.registers.position;
        let mut reader = self.reader();
        let entry = reader.read::<FieldEntry<'_>>()?;
        let next = offset(reader.position());
        match entry {
            FieldEntry::Unit { name, bits } => self.advance_listing(Some(name), bits, host)?,
            FieldEntry::Gap { bits } => self.advance_listing(None, bits, host)?,
            FieldEntry::Access {
                kind,
                attribute,
                length,
            } => self.fork_group(|group, _| Group {
                access: Access {
                    kind,
                    attribute,
                    length,
                    ..group.access
                },
                ..group
            })?,
            FieldEntry::Connection(path) => {
                let mut effort = 0;
                let found = self
                    .memory
                    .resolve(self.registers.scope, &path, &mut effort);
                self.memory.charge(effort);
                let connection = self.memory.object(found.ok_or(Error::UndefinedName)?);
                self.attach_connection(connection)?;
            }
            FieldEntry::Descriptor(bytes) => {
                let length = bytes.len();
                let start = index(next).saturating_sub(length);
                let block = self.memory.allocate_copy(start, length)?;
                self.attach_connection(Value::Buffer { block })?;
            }
        }
        self.registers.position = next;
        Ok(())
    }

    fn attach_connection(&mut self, connection: Value) -> Result<()> {
        if !matches!(connection, Value::Buffer { .. }) {
            return Err(Error::UnexpectedType);
        }
        let connection = self.memory.own(connection)?;
        self.fork_group(|group, position| Group {
            connection,
            start: position,
            ..group
        })
    }

    fn open_listing(&mut self) -> Result<()> {
        let (target, register, bank, flags) = match self.record.activity {
            Activity::Operation(Operation::Field) => {
                (self.region(0)?, Value::Nothing, 0, self.integer(1)?)
            }
            Activity::Operation(Operation::BankField) => (
                self.region(0)?,
                self.register(1)?,
                self.integer(2)?,
                self.integer(3)?,
            ),
            _ => (self.register(0)?, self.register(1)?, 0, self.integer(2)?),
        };
        let [flags, ..] = flags.to_le_bytes();
        let FieldFlags {
            access,
            is_locked,
            update,
        } = FieldFlags::from_bits(flags);
        let access = Access {
            kind: access,
            is_locked,
            update,
            ..Access::default()
        };
        let block = self.memory.allocate_group()?;
        let group = Group {
            access,
            target,
            register,
            bank,
            connection: Value::Nothing,
            start: 0,
        };
        self.memory.set_group(block, &group);
        self.truncate(0);
        self.push(Value::Boxed { block });
        self.push(Value::Position { position: 0 });
        self.record.stage = 1;
        Ok(())
    }

    fn region(&mut self, operand: u32) -> Result<Value> {
        let slot = self.resolve(operand)?;
        match self.memory.object(slot) {
            region @ Value::Region { .. } => Ok(region),
            _ => Err(Error::UnexpectedType),
        }
    }

    fn register(&mut self, operand: u32) -> Result<Value> {
        let slot = self.resolve(operand)?;
        match self.memory.object(slot) {
            unit @ Value::FieldUnit { .. } => Ok(unit),
            _ => Err(Error::UnexpectedType),
        }
    }

    fn fork_group(&mut self, change: impl FnOnce(Group, u32) -> Group) -> Result<()> {
        let group = self.memory.group(self.block_operand(GROUP));
        let group = change(group, self.position_operand(CURSOR));
        let block = self.memory.allocate_group()?;
        self.memory.set_group(block, &group);
        self.set_operand(GROUP, Value::Boxed { block });
        Ok(())
    }

    fn advance_listing(
        &mut self,
        name: Option<Segment>,
        length: u32,
        host: &mut dyn Host,
    ) -> Result<()> {
        let offset = self.position_operand(CURSOR);
        let position = offset.checked_add(length).ok_or(Error::ValueOutOfRange)?;
        let mut is_duplicate = false;
        if let Some(name) = name {
            let unit = Value::FieldUnit {
                group: self.block_operand(GROUP),
                offset,
                length,
            };
            let outcome = self.declare_at(self.registers.scope, name, unit);
            is_duplicate =
                outcome == Err(Error::DuplicateName) && self.activation() == Activity::Definition;
            if !is_duplicate {
                outcome?;
            }
        }
        self.set_operand(CURSOR, Value::Position { position });
        if is_duplicate {
            host.diagnose(self.describe_fault(Error::DuplicateName));
        }
        Ok(())
    }
}

const fn is_scope(operation: Operation) -> bool {
    matches!(
        operation,
        Operation::Scope
            | Operation::Device
            | Operation::Processor
            | Operation::PowerResource
            | Operation::ThermalZone
    )
}
