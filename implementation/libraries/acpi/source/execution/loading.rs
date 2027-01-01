// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Definition blocks at run time: loaded from memory, regions and buffers, executed, unloaded.

use crate::bytecode::operation::{Operation, Signature};
use crate::execution::engine::HEAD;
use crate::execution::storage::Storage;
use crate::foundation::address::AddressSpace;
use crate::foundation::checksum;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::size;
use crate::foundation::platform::{Location, Width};
use crate::foundation::slice;
use crate::machine::host::{Fault, Host, TableQuery};
use crate::machine::memory::{Memory, index, offset};
use crate::machine::state::Machine;
use crate::machine::value::{Activity, Block, Slot, Value};
use crate::table::system::header::HEADER_LENGTH;

const LENGTH_FIELD: u64 = 4;
const REVISION_FIELD: usize = 8;
const CHECKSUM_FIELD: usize = 9;

const SIGNATURE_LENGTH: usize = 4;
const MANUFACTURER_LENGTH: usize = 6;
const PRODUCT_LENGTH: usize = 8;

const LOCATE: u8 = 0;
const FETCHED: u8 = 1;
const MEASURE: u8 = 2;
const RESERVE: u8 = 3;
const COPY: u8 = 4;
const LOADED: u8 = 5;
const INTRODUCE: u8 = 6;
const READY: u8 = 7;
const FOUND: u8 = 8;

const ADDRESS: u32 = 0;
const BLOCK: u32 = 1;
const PROGRESS: u32 = 2;

impl Machine<'_> {
    pub(crate) fn manage_tables(
        &mut self,
        operation: Operation,
        host: &mut dyn Host,
    ) -> Result<()> {
        if operation == Operation::Unload {
            return self.unload_handle(host);
        }
        match self.load_further(operation, host) {
            Err(Error::ValueOutOfRange) => self.refuse_definition(operation, host),
            outcome => outcome,
        }
    }

    fn refuse_definition(&mut self, operation: Operation, host: &mut dyn Host) -> Result<()> {
        let target = if operation == Operation::Load {
            self.operand(1)
        } else {
            Value::Nothing
        };
        let fault = self.describe_fault(Error::ValueOutOfRange);
        let refusal = Value::Integer { value: 0 };
        self.conclude(refusal, target, Storage::Converting, host)?;
        host.diagnose(fault);
        Ok(())
    }

    fn load_further(&mut self, operation: Operation, host: &mut dyn Host) -> Result<()> {
        let first = first_result(operation);
        match (operation, self.record.stage) {
            (Operation::Load, LOCATE) => self.locate_definition(),
            (_, LOCATE) => self.search_definition(host),
            (_, FETCHED) => {
                let block = self.convert_to_buffer(self.operand(first))?;
                self.load_from_buffer(first, block)
            }
            (_, MEASURE) => self.measure_definition(first, host),
            (_, RESERVE) => self.reserve_definition(first),
            (_, COPY) => self.copy_definition(first, host),
            (_, LOADED) => {
                self.begin_introduction(first);
                Ok(())
            }
            (_, INTRODUCE) => {
                if !self.introduce_next(first.wrapping_add(1), self.operand(first))? {
                    self.record.stage = READY;
                }
                Ok(())
            }
            _ => self.finish_loading(operation, first, host),
        }
    }

    fn locate_definition(&mut self) -> Result<()> {
        let slot = self.resolve(0)?;
        match self.memory.object(slot) {
            Value::Region { block } => {
                let region = self.memory.region(block);
                if region.space != AddressSpace::SystemMemory {
                    return Err(Error::UnexpectedType);
                }
                self.push(Value::Integer {
                    value: region.address,
                });
                self.record.stage = MEASURE;
                Ok(())
            }
            Value::Buffer { block } => self.load_from_buffer(first_result(Operation::Load), block),
            Value::FieldUnit { .. } | Value::BufferField { .. } => {
                self.record.stage = FETCHED;
                self.deliver_node(slot)
            }
            _ => Err(Error::UnexpectedType),
        }
    }

    fn load_from_buffer(&mut self, first: u32, source: Block) -> Result<()> {
        let length = declared_length(self.memory.bytes(source))?;
        let block = self.memory.allocate_definition(length)?;
        self.memory.copy(
            Memory::start(source),
            Memory::definition_start(block),
            length,
        );
        self.start_definition(first, block, Slot::ROOT)
    }

    fn start_definition(&mut self, first: u32, block: Block, scope: Slot) -> Result<()> {
        self.truncate(first);
        self.record.stage = LOADED;
        self.begin_definition(block, scope)?;
        if self.record.activity != Activity::Definition {
            self.record.stage = FOUND;
        }
        Ok(())
    }

    fn search_definition(&mut self, host: &mut dyn Host) -> Result<()> {
        self.settle_texts(0..5)?;
        let query = TableQuery {
            signature: self.text(0),
            manufacturer: self.text(1),
            product: self.text(2),
        };
        if query.signature.length() > SIGNATURE_LENGTH
            || query.manufacturer.length() > MANUFACTURER_LENGTH
            || query.product.length() > PRODUCT_LENGTH
        {
            return Err(Error::InvalidText);
        }
        let Some(table) = host.find_table(query) else {
            return self.finish(Value::Integer { value: 0 });
        };
        self.push(Value::Integer {
            value: table.address,
        });
        self.record.stage = MEASURE;
        Ok(())
    }

    fn measure_definition(&mut self, first: u32, host: &mut dyn Host) -> Result<()> {
        let address = self.integer(first.wrapping_add(ADDRESS))?;
        let location = Location::Memory { address }.advanced(LENGTH_FIELD);
        let location = location.filter(|location| location.fits(Width::DoubleWord));
        let location = location.ok_or(Error::ValueOutOfRange)?;
        let length = host.read(location, Width::DoubleWord)?;
        self.push(Value::Integer { value: length });
        self.record.stage = RESERVE;
        Ok(())
    }

    fn reserve_definition(&mut self, first: u32) -> Result<()> {
        let address = self.integer(first.wrapping_add(ADDRESS))?;
        let length = self.integer(first.wrapping_add(BLOCK))?;
        if address.checked_add(length).is_none() {
            return Err(Error::ValueOutOfRange);
        }
        let block = self.memory.allocate_definition(size(length))?;
        self.set_operand(first.wrapping_add(BLOCK), Value::Definition { block });
        self.push(Value::Position { position: 0 });
        self.record.stage = COPY;
        Ok(())
    }

    fn copy_definition(&mut self, first: u32, host: &mut dyn Host) -> Result<()> {
        let address = self.integer(first.wrapping_add(ADDRESS))?;
        let block = self.block_operand(first.wrapping_add(BLOCK));
        let position = self.position_operand(first.wrapping_add(PROGRESS));
        let length = offset(self.memory.definition_bytes(block).len());
        let remaining = length.saturating_sub(position);
        if remaining == 0 {
            let scope = self.root_scope()?;
            return self.start_definition(first, block, scope);
        }
        let address = address.wrapping_add(position.into());
        let is_wide = remaining >= u32::from(Width::QuadWord.bytes()) && address.is_multiple_of(8);
        let width = if is_wide {
            Width::QuadWord
        } else {
            Width::Byte
        };
        let value = host.read(Location::Memory { address }, width)?;
        let bytes = value.to_le_bytes();
        let source = bytes.get(..width.bytes().into()).unwrap_or_default();
        let target = self.memory.definition_bytes_mut(block);
        let target = target.get_mut(index(position)..).unwrap_or_default();
        slice::copy(source, target);
        let position = position.wrapping_add(width.bytes().into());
        self.set_operand(first.wrapping_add(PROGRESS), Value::Position { position });
        Ok(())
    }

    fn root_scope(&mut self) -> Result<Slot> {
        if self.text(3).length() == 0 {
            Ok(Slot::ROOT)
        } else {
            self.resolve_text(self.registers.scope, self.operand(3))
        }
    }

    fn begin_introduction(&mut self, first: u32) {
        if self.memory.has_ever_started() {
            self.memory.introduce_definition(self.block_operand(first));
            self.push(Value::Position { position: 0 });
            self.record.stage = INTRODUCE;
        } else {
            self.record.stage = READY;
        }
    }

    fn finish_loading(
        &mut self,
        operation: Operation,
        first: u32,
        host: &mut dyn Host,
    ) -> Result<()> {
        let handle = self.operand(first);
        if operation == Operation::Load {
            let success = Value::Integer {
                value: self.integer_mask,
            };
            let placement = (handle, self.operand(1));
            return self.conclude_with(success, placement, Storage::Converting, host);
        }
        let scope = match self.text(4).bytes().first() {
            None => return self.finish(handle),
            Some(b'\\' | b'^') => self.registers.scope,
            Some(_) => self.root_scope()?,
        };
        let target = Value::NodeReference {
            slot: self.resolve_text(scope, self.operand(4))?,
        };
        let placement = (self.operand(5), target);
        self.conclude_with(handle, placement, Storage::Converting, host)
    }

    pub(crate) fn begin_definition(&mut self, block: Block, scope: Slot) -> Result<()> {
        let table = self.memory.definition_bytes(block);
        if declared_length(table)? != table.len() {
            return Err(Error::ValueOutOfRange);
        }
        if let Some(block) = self.memory.find_definition(block, scope) {
            return self.deliver(Value::Definition { block });
        }
        let table = self.memory.definition_bytes(block);
        let is_first = self.memory.definitions == Block::NONE && table.starts_with(b"DSDT");
        let is_narrow = table
            .get(REVISION_FIELD)
            .is_some_and(|revision| *revision < 2);
        let start = Memory::definition_start(block);
        let end = start.saturating_add(table.len());
        self.begin(
            Activity::Definition,
            Signature::default(),
            self.record.limit,
        )?;
        if is_first {
            self.integer_mask = if is_narrow { u32::MAX.into() } else { u64::MAX };
        }
        self.memory.register_definition(block, scope);
        self.push(Value::Definition { block });
        self.enter_frame(scope, self.control.level);
        self.registers.position = offset(start.saturating_add(HEADER_LENGTH));
        self.record.limit = offset(end);
        Ok(())
    }

    pub(crate) fn finish_definition(&mut self, host: &mut dyn Host) -> Result<()> {
        let block = self.block_operand(HEAD);
        let definition = self.memory.definition(block);
        if let Err(error) = checksum::verify(self.memory.definition_bytes(block)) {
            host.diagnose(Fault {
                error,
                method: None,
                definition: Some(definition),
                offset: CHECKSUM_FIELD,
            });
        }
        self.memory.settle_definition(block);
        host.loaded(definition);
        self.leave_frame();
        self.finish(Value::Definition { block })
    }

    pub(crate) fn abandon_loading(&mut self, host: &mut dyn Host) {
        let position = match self.record.activity {
            Activity::Operation(operation) => first_result(operation),
            _ => 0,
        };
        if (LOADED..FOUND).contains(&self.record.stage)
            && self.operand_count() > position
            && let Value::Definition { block } = self.operand(position)
            && self.memory.is_loaded(block)
        {
            self.unload_definition(block, host);
        }
    }

    pub(crate) fn withdraw_definition(&mut self, block: Block) {
        let first = self.memory.definition_nodes(block);
        self.memory.remove_owned(first);
        self.memory.retire_definition(block);
    }

    pub(crate) fn unload_definition(&mut self, block: Block, host: &mut dyn Host) {
        self.withdraw_definition(block);
        host.unloaded(self.memory.definition(block));
    }

    fn unload_handle(&mut self, host: &mut dyn Host) -> Result<()> {
        let Value::Definition { block } = self.examine(self.operand(0))? else {
            return Err(Error::UnexpectedType);
        };
        if !self.memory.is_loaded(block) {
            return Err(Error::StaleHandle);
        }
        self.unload_definition(block, host);
        self.finish(Value::Nothing)
    }
}

const fn first_result(operation: Operation) -> u32 {
    if matches!(operation, Operation::Load) {
        2
    } else {
        6
    }
}

fn declared_length(table: &[u8]) -> Result<usize> {
    let field = table
        .get(4..)
        .and_then(|field| field.first_chunk())
        .ok_or(Error::ValueOutOfRange)?;
    let length = index(u32::from_le_bytes(*field));
    if length < HEADER_LENGTH || length > table.len() {
        return Err(Error::ValueOutOfRange);
    }
    Ok(length)
}
