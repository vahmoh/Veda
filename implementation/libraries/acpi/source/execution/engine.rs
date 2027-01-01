// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The heart of the interpreter: a stack of control records, advanced one small step at a time.

use crate::bytecode::attribute::MethodFlags;
use crate::bytecode::length::PackageLength;
use crate::bytecode::operation::{Argument, Operation, Signature};
use crate::bytecode::token::{FIRST_ARGUMENT, FIRST_LOCAL, LAST_ARGUMENT, LAST_LOCAL, Token};
use crate::execution::aggregate::COMPUTE;
use crate::foundation::error::{Error, Result};
use crate::foundation::name::Path;
use crate::foundation::reader::Reader;
use crate::foundation::slice::padded;
use crate::machine::host::{Direction, Host};
use crate::machine::memory::{CELL_SIZE, index, offset};
use crate::machine::state::{Machine, Registers};
use crate::machine::value::{Activity, Block, Record, Slot, Value};

pub(crate) const HEAD: u32 = 0;
pub(crate) const ARGUMENTS: u32 = 1;
pub(crate) const LOCALS: u32 = 8;
pub(crate) const CONTEXT: u32 = 16;
pub(crate) const OWNER: u32 = 17;
const RESULT: u32 = 18;

const RECORD_SPAN: u32 = 24;
const INITIAL_CAPACITY: u32 = 64;
const REVISION: u64 = 2;

impl Machine<'_> {
    #[inline]
    pub(crate) fn step(&mut self, host: &mut dyn Host) -> Result<()> {
        self.memory.charge(1);
        match self.record.signature.first() {
            Some(argument) if self.expects_term(argument) => self.evaluate_term(host),
            Some(argument) => self.proceed(argument, host),
            None => self.execute(host),
        }
    }

    #[inline(never)]
    fn proceed(&mut self, argument: Argument, host: &mut dyn Host) -> Result<()> {
        match argument {
            Argument::Object | Argument::SuperName | Argument::Target => {
                self.evaluate_location(argument)
            }
            Argument::Name => self.take_name(),
            Argument::Byte => self.take_immediate::<1>(),
            Argument::Word => self.take_immediate::<2>(),
            Argument::DoubleWord => self.take_immediate::<4>(),
            Argument::Bytes => self.finish_buffer(),
            Argument::Elements => self.continue_package(),
            Argument::Terms => self.continue_block(host),
            Argument::Term | Argument::Fields => self.attempt(host),
        }
    }

    #[inline]
    const fn expects_term(&self, argument: Argument) -> bool {
        match argument {
            Argument::Term => true,
            Argument::Terms => {
                self.record.stage != 0 && self.registers.position < self.record.limit
            }
            Argument::Elements => self.record.stage == COMPUTE,
            _ => false,
        }
    }

    #[inline(never)]
    fn execute(&mut self, host: &mut dyn Host) -> Result<()> {
        match self.record.activity {
            Activity::Operation(operation) if !self.control.is_dry => self.operate(operation, host),
            _ => self.attempt(host),
        }
    }

    pub(crate) fn attempt(&mut self, host: &mut dyn Host) -> Result<()> {
        let (registers, record) = (self.registers, self.record);
        let outcome = self.perform(host);
        if matches!(outcome, Err(Error::MemoryExhausted | Error::Pending)) {
            (self.registers, self.record) = (registers, record);
        }
        outcome
    }

    fn perform(&mut self, host: &mut dyn Host) -> Result<()> {
        match (self.record.signature.first(), self.record.activity) {
            (Some(Argument::Terms), _) if self.record.stage == 0 => self.enter_block(),
            (Some(Argument::Terms), _) => self.leave_block(host),
            (Some(_), _) => self.continue_fields(host),
            _ if self.control.is_dry => self.finish(Value::Nothing),
            (_, Activity::Operation(operation)) => self.operate_rarely(operation, host),
            (_, Activity::Invocation) => self.invoke(host),
            (_, Activity::Transfer) => self.transfer(host),
            (_, Activity::Commitment) => self.commit(host),
            (_, Activity::Location) => self.find_function(host),
            (_, Activity::Initialization) => self.initialize_next(),
            (_, Activity::Announcement) => self.announce_next(),
            (_, Activity::Completion | Activity::Definition) => {
                self.control.is_finished = true;
                Ok(())
            }
        }
    }

    pub(crate) fn initialize_stack(&mut self) -> Result<()> {
        self.registers = Registers {
            stack: self
                .memory
                .allocate_bytes(index(INITIAL_CAPACITY).saturating_mul(CELL_SIZE))?,
            capacity: INITIAL_CAPACITY,
            top: 1,
            ..Registers::default()
        };
        self.record = Record::default();
        self.result = Value::Nothing;
        Ok(())
    }

    #[inline]
    const fn operand_cell(&self, position: u32) -> u32 {
        self.registers
            .cell(self.registers.base.wrapping_add(1).wrapping_add(position))
    }

    #[inline]
    pub(crate) fn operand(&self, position: u32) -> Value {
        self.memory.value(self.operand_cell(position))
    }

    pub(crate) const fn operand_count(&self) -> u32 {
        self.registers
            .top
            .wrapping_sub(self.registers.base)
            .wrapping_sub(1)
    }

    pub(crate) fn block_operand(&self, position: u32) -> Block {
        match self.operand(position) {
            Value::Buffer { block }
            | Value::Package { block }
            | Value::Region { block }
            | Value::Definition { block }
            | Value::Boxed { block } => block,
            _ => Block::NONE,
        }
    }

    pub(crate) fn slot_operand(&self, position: u32) -> Slot {
        self.operand(position).slot()
    }

    pub(crate) fn position_operand(&self, position: u32) -> u32 {
        if let Value::Position { position } = self.operand(position) {
            position
        } else {
            0
        }
    }

    #[inline]
    pub(crate) fn set_operand(&mut self, position: u32, value: Value) {
        self.memory.set_value(self.operand_cell(position), value);
    }

    #[inline]
    pub(crate) fn push(&mut self, value: Value) {
        self.memory
            .set_value(self.registers.cell(self.registers.top), value);
        self.registers.top = self.registers.top.wrapping_add(1);
    }

    #[inline]
    pub(crate) const fn truncate(&mut self, operands: u32) {
        self.registers.top = self.registers.base.wrapping_add(1).wrapping_add(operands);
    }

    pub(crate) fn ensure_capacity_after(&mut self, operands: u32) -> Result<()> {
        self.ensure_capacity(self.registers.base.wrapping_add(1).wrapping_add(operands))
    }

    #[inline]
    fn ensure_capacity(&mut self, top: u32) -> Result<()> {
        if self.registers.capacity.wrapping_sub(top) > RECORD_SPAN {
            Ok(())
        } else {
            self.grow()
        }
    }

    fn grow(&mut self) -> Result<()> {
        let capacity = self.registers.capacity.saturating_mul(2);
        let stack = self
            .memory
            .allocate_bytes(index(capacity).saturating_mul(CELL_SIZE))?;
        let length = index(self.registers.top).saturating_mul(CELL_SIZE);
        let (source, target) = (self.registers.stack, stack);
        self.memory
            .copy(Self::stack_start(source), Self::stack_start(target), length);
        self.registers.stack = stack;
        self.registers.capacity = capacity;
        Ok(())
    }

    fn stack_start(block: Block) -> usize {
        index(block.0.saturating_add(1)).saturating_mul(CELL_SIZE)
    }

    #[inline]
    pub(crate) fn begin(
        &mut self,
        activity: Activity,
        signature: Signature,
        limit: u32,
    ) -> Result<()> {
        let base = self.registers.top;
        self.ensure_capacity(base)?;
        self.save_record();
        let distance = u8::try_from(base.wrapping_sub(self.registers.base))
            .map_err(|_| Error::InvalidInstruction)?;
        self.record = Record {
            activity,
            distance,
            stage: 0,
            signature,
            limit,
            start: self.registers.position,
        };
        self.registers.base = base;
        self.registers.top = base.wrapping_add(1);
        Ok(())
    }

    pub(crate) fn save_record(&mut self) {
        self.memory
            .set_cell(self.registers.cell(self.registers.base), self.record.pack());
    }

    pub(crate) fn load_record(&mut self) {
        self.record = self.record_at(self.registers.base);
    }

    fn record_at(&self, position: u32) -> Record {
        Record::unpack(self.memory.cell(self.registers.cell(position)))
    }

    #[inline]
    pub(crate) fn pop(&mut self) {
        self.registers.top = self.registers.base;
        self.registers.base = self
            .registers
            .base
            .wrapping_sub(self.record.distance.into());
        self.load_record();
    }

    #[inline]
    pub(crate) fn finish(&mut self, value: Value) -> Result<()> {
        self.pop();
        self.deliver(value)
    }

    #[inline(never)]
    pub(crate) fn finish_reporting(
        &mut self,
        value: Value,
        error: Error,
        host: &mut dyn Host,
    ) -> Result<()> {
        let fault = self.describe_fault(error);
        self.finish(value)?;
        host.diagnose(fault);
        Ok(())
    }

    #[inline]
    pub(crate) fn deliver(&mut self, value: Value) -> Result<()> {
        match self.record.signature.first() {
            Some(Argument::Terms) => {
                self.keep_result(value);
                self.control.is_dry = false;
            }
            Some(Argument::Term) if value.is_reference() => return self.deliver_rarely(value),
            Some(Argument::Term) | None => self.accept(value),
            _ => return self.deliver_rarely(value),
        }
        Ok(())
    }

    #[inline(never)]
    fn deliver_rarely(&mut self, value: Value) -> Result<()> {
        match self.record.signature.first() {
            Some(Argument::Term) if wants_value(self.record.activity) => {
                return self.begin_reading(value);
            }
            Some(Argument::Elements) => {
                self.deliver_element(value);
                return Ok(());
            }
            Some(Argument::Object | Argument::Target)
                if !is_location(value) && !is_examining(self.record.activity) =>
            {
                return Err(Error::UnexpectedType);
            }
            _ => {}
        }
        self.accept(value);
        Ok(())
    }

    #[inline]
    fn accept(&mut self, value: Value) {
        self.push(value);
        self.record.signature = self.record.signature.rest();
    }

    #[inline]
    const fn keep_result(&mut self, value: Value) {
        if !matches!(value, Value::Nothing) {
            self.result = value;
        }
    }

    pub(crate) fn failing_position(&self) -> u32 {
        let (mut base, mut record) = (self.registers.base, self.record);
        while !is_evaluating(&record) && record.activity != Activity::Completion {
            base = base.wrapping_sub(record.distance.into());
            record = self.record_at(base);
        }
        record.start
    }

    pub(crate) fn parent_record(&self) -> Record {
        let distance = self.record.distance.into();
        self.record_at(self.registers.base.wrapping_sub(distance))
    }

    #[inline]
    pub(crate) fn reader(&self) -> Reader<'_> {
        let start = index(self.registers.position);
        let code = self.memory.code().get(start..index(self.record.limit));
        Reader::at(code.unwrap_or_default(), start)
    }

    pub(crate) fn operand_path(&self, operand: u32) -> Result<Path<'_>> {
        let start = index(self.position_operand(operand));
        Reader::at(self.memory.code().get(start..).unwrap_or_default(), start).read()
    }

    pub(crate) fn resolve(&mut self, operand: u32) -> Result<Slot> {
        let mut effort = 0;
        let found = self.memory.resolve(
            self.registers.scope,
            &self.operand_path(operand)?,
            &mut effort,
        );
        self.memory.charge(effort);
        found.ok_or(Error::UndefinedName)
    }

    #[inline]
    fn evaluate_term(&mut self, host: &mut dyn Host) -> Result<()> {
        self.record.start = self.registers.position;
        let mut reader = self.reader();
        let byte = reader.read::<u8>()?;
        let next = offset(reader.position());
        if let Some(position) = variable_position(byte) {
            self.registers.position = next;
            self.deliver_variable(position, host)
        } else if let Some(operation) = Operation::primary(byte) {
            self.begin_operation(operation, next)
        } else {
            self.evaluate_token()
        }
    }

    #[inline]
    fn deliver_variable(&mut self, position: u32, host: &mut dyn Host) -> Result<()> {
        let value = self.memory.value(self.variable_cell(position));
        let is_operand = self.record.signature.first() == Some(Argument::Term);
        if !is_operand || !matches!(value, Value::Integer { .. }) {
            return self.deliver_unusual_variable(position, host);
        }
        self.accept(value);
        Ok(())
    }

    fn deliver_unusual_variable(&mut self, position: u32, host: &mut dyn Host) -> Result<()> {
        let value = self.variable(position);
        let is_described = self.record.activity == Activity::Operation(Operation::Concatenate);
        if self.control.is_dry || is_described || value != Value::Uninitialized {
            return self.deliver(value);
        }
        let fault = self.describe_fault(Error::UninitializedValue);
        let value = Value::Integer { value: 0 };
        self.deliver(value)?;
        self.set_variable(position, value);
        host.diagnose(fault);
        Ok(())
    }

    fn evaluate_token(&mut self) -> Result<()> {
        let mut reader = self.reader();
        let token = reader.read::<Token<'_>>()?;
        let next = offset(reader.position());
        let value = match token {
            Token::Integer(value) => Value::Integer {
                value: value & self.integer_mask,
            },
            Token::Operation(operation) => return self.begin_operation(operation, next),
            Token::Name(path) => {
                let mut effort = 0;
                let found = self
                    .memory
                    .resolve(self.registers.scope, &path, &mut effort);
                self.memory.charge(effort);
                self.registers.position = next;
                return self.evaluate_name(found);
            }
            Token::String(text) => {
                let length = text.length();
                Value::String {
                    block: self.copy_text(next, length)?,
                }
            }
            Token::Revision => Value::Integer { value: REVISION },
            Token::Debug => Value::Debug,
            Token::Local(_) | Token::Argument(_) => return Err(Error::InvalidInstruction),
        };
        self.registers.position = next;
        self.deliver(value)
    }

    pub(crate) fn copy_text(&mut self, end: u32, length: usize) -> Result<Block> {
        let start = index(end).saturating_sub(length.saturating_add(1));
        self.memory.allocate_copy(start, length)
    }

    fn evaluate_name(&mut self, found: Option<Slot>) -> Result<()> {
        let object = found.map(|slot| (slot, self.memory.object(slot)));
        match object {
            Some((slot, Value::Method { flags, .. })) => {
                self.begin_call(slot, MethodFlags::from_bits(flags).arguments)
            }
            Some((slot, Value::InterfaceQuery)) => self.begin_call(slot, 1),
            _ if self.control.is_dry => self.deliver(Value::Nothing),
            Some((slot, _)) => self.deliver_node(slot),
            None => Err(Error::UndefinedName),
        }
    }

    fn begin_call(&mut self, slot: Slot, arguments: u8) -> Result<()> {
        self.begin(
            Activity::Invocation,
            Signature::of_method(arguments),
            self.record.limit,
        )?;
        self.push(Value::NodeReference { slot });
        Ok(())
    }

    pub(crate) fn call_with(
        &mut self,
        slot: Slot,
        arguments: impl Iterator<Item = Value>,
    ) -> Result<()> {
        self.begin(
            Activity::Invocation,
            Signature::default(),
            self.record.limit,
        )?;
        self.push(Value::NodeReference { slot });
        arguments.for_each(|argument| self.push(argument));
        Ok(())
    }

    pub(crate) fn deliver_node(&mut self, slot: Slot) -> Result<()> {
        let content = self.content(slot)?;
        self.deliver_content(content)
    }

    pub(crate) fn deliver_content(&mut self, content: Value) -> Result<()> {
        if matches!(content, Value::FieldUnit { .. }) {
            self.begin_transfer(content, Direction::Read, Value::Nothing)
        } else {
            self.deliver(content)
        }
    }

    pub(crate) fn content(&mut self, slot: Slot) -> Result<Value> {
        match self.memory.object(slot) {
            Value::Uninitialized => Err(Error::UninitializedValue),
            Value::BufferField {
                is_slice,
                block,
                offset,
                length,
            } => self.read_buffer_field(block, (offset, length), is_slice),
            value @ (Value::Integer { .. }
            | Value::String { .. }
            | Value::Buffer { .. }
            | Value::Package { .. }
            | Value::FieldUnit { .. }
            | Value::Definition { .. }
            | Value::NodeReference { .. }
            | Value::LocalReference { .. }
            | Value::ElementReference { .. }
            | Value::ByteReference { .. }) => Ok(value),
            _ => Ok(Value::Alias { slot }),
        }
    }

    pub(crate) fn element_content(&mut self, element: Value) -> Result<Value> {
        match element {
            Value::Uninitialized => Err(Error::UninitializedValue),
            Value::Alias { slot } => self.content(slot),
            Value::UnresolvedName { slot, position } => {
                let slot = self.resolve_late(slot, position)?;
                self.content(slot)
            }
            _ => Ok(element),
        }
    }

    pub(crate) fn begin_operation(&mut self, operation: Operation, next: u32) -> Result<()> {
        let is_block = self.record.signature.first() == Some(Argument::Terms);
        if operation.is_statement() && !is_block {
            return Err(Error::InvalidInstruction);
        }
        self.registers.position = next;
        let mut limit = self.record.limit;
        if operation.is_enclosed() {
            let mut reader = self.reader();
            let content = PackageLength::open(&mut reader)?;
            limit = offset(reader.position());
            self.registers.position = offset(content.position());
            if self.control.is_dry {
                self.registers.position = limit;
                if operation == Operation::If {
                    self.skip_alternative()?;
                }
                return self.deliver(Value::Nothing);
            }
        }
        self.begin(Activity::Operation(operation), operation.signature(), limit)?;
        if operation == Operation::While {
            self.push(Value::Position {
                position: self.registers.position,
            });
        }
        Ok(())
    }

    fn evaluate_location(&mut self, kind: Argument) -> Result<()> {
        self.record.start = self.registers.position;
        let mut reader = self.reader();
        let token = reader.read::<Token<'_>>()?;
        let next = offset(reader.position());
        let location = match token {
            Token::Integer(_) | Token::Revision => Value::Nothing,
            Token::Local(index) => Value::Local { index },
            Token::Argument(index) => Value::Argument { index },
            Token::Debug => Value::Debug,
            Token::String(_) => return Err(Error::InvalidInstruction),
            Token::Operation(operation) => return self.begin_operation(operation, next),
            Token::Name(path) => {
                let mut effort = 0;
                let found = self
                    .memory
                    .resolve(self.registers.scope, &path, &mut effort);
                self.memory.charge(effort);
                self.registers.position = next;
                return self.locate_name(kind, found);
            }
        };
        self.registers.position = next;
        self.accept(location);
        Ok(())
    }

    fn locate_name(&mut self, kind: Argument, found: Option<Slot>) -> Result<()> {
        let Some(slot) = found else {
            if kind != Argument::Object && !self.control.is_dry {
                return Err(Error::UndefinedName);
            }
            self.accept(Value::Nothing);
            return Ok(());
        };
        match self.memory.object(slot) {
            Value::Method { flags, .. } if kind != Argument::Object => {
                self.begin_call(slot, MethodFlags::from_bits(flags).arguments)
            }
            _ => {
                self.accept(Value::NodeReference { slot });
                Ok(())
            }
        }
    }

    fn take_name(&mut self) -> Result<()> {
        let position = self.registers.position;
        let mut reader = self.reader();
        reader.read::<Path<'_>>()?;
        self.registers.position = offset(reader.position());
        self.accept(Value::Position { position });
        Ok(())
    }

    fn take_immediate<const WIDTH: usize>(&mut self) -> Result<()> {
        let mut reader = self.reader();
        let bytes = reader.array::<WIDTH>()?;
        self.registers.position = offset(reader.position());
        self.accept(Value::Integer {
            value: u64::from_le_bytes(padded(&bytes)),
        });
        Ok(())
    }

    fn continue_block(&mut self, host: &mut dyn Host) -> Result<()> {
        match self.record.activity {
            Activity::Operation(Operation::If) => self.continue_condition(),
            Activity::Operation(Operation::While) => self.continue_loop(),
            _ => self.attempt(host),
        }
    }

    fn continue_condition(&mut self) -> Result<()> {
        let is_taken = self.record.stage != 0;
        if !is_taken && self.is_satisfied(0)? {
            self.record.stage = 1;
            return Ok(());
        }
        self.registers.position = self.record.limit;
        self.pop();
        if let Some((start, limit)) = self.alternative()? {
            if !is_taken {
                let signature = Operation::Else.signature();
                self.begin(Activity::Operation(Operation::Else), signature, limit)?;
                self.registers.position = start;
                self.record.stage = 1;
                return Ok(());
            }
            self.registers.position = limit;
        }
        self.deliver(Value::Nothing)
    }

    fn continue_loop(&mut self) -> Result<()> {
        if self.record.stage != 0 {
            self.repeat();
            return Ok(());
        }
        if !self.is_satisfied(1)? {
            self.registers.position = self.record.limit;
            return self.finish(Value::Nothing);
        }
        self.record.stage = 1;
        Ok(())
    }

    #[inline]
    fn is_satisfied(&mut self, condition: u32) -> Result<bool> {
        let value = self.integer(condition)?;
        self.keep_result(Value::Integer { value });
        Ok(value != 0)
    }

    fn repeat(&mut self) {
        self.registers.position = self.position_operand(0);
        self.truncate(1);
        self.record.stage = 0;
        self.record.signature = Operation::While.signature();
    }

    fn enter_block(&mut self) -> Result<()> {
        match self.record.activity {
            Activity::Operation(Operation::Method) => return self.declare_method(),
            Activity::Operation(operation) => self.open_scope(operation)?,
            _ => {}
        }
        self.record.stage = 1;
        Ok(())
    }

    fn leave_block(&mut self, host: &mut dyn Host) -> Result<()> {
        match self.record.activity {
            Activity::Operation(_) => {
                self.close_scope();
                self.finish(Value::Nothing)
            }
            Activity::Definition => self.finish_definition(host),
            _ => self.finish_method(self.result),
        }
    }

    fn alternative(&self) -> Result<Option<(u32, u32)>> {
        let mut reader = self.reader();
        if reader.read::<u8>().map(u16::from) != Ok(Operation::Else.encoding()) {
            return Ok(None);
        }
        let content = PackageLength::open(&mut reader)?;
        Ok(Some((
            offset(content.position()),
            offset(reader.position()),
        )))
    }

    fn skip_alternative(&mut self) -> Result<()> {
        if let Some((_, limit)) = self.alternative()? {
            self.registers.position = limit;
        }
        Ok(())
    }

    pub(crate) fn leave_loop(&mut self, is_repeated: bool) -> Result<()> {
        while self.record.activity != Activity::Operation(Operation::While) {
            if !matches!(self.record.activity, Activity::Operation(_)) {
                return Err(Error::InvalidInstruction);
            }
            self.close_scope();
            self.pop();
        }
        if is_repeated {
            self.repeat();
            return Ok(());
        }
        self.registers.position = self.record.limit;
        self.finish(Value::Nothing)
    }

    #[inline]
    pub(crate) const fn variable_cell(&self, position: u32) -> u32 {
        self.registers
            .cell(self.registers.frame.wrapping_add(1).wrapping_add(position))
    }

    #[inline]
    pub(crate) fn variable(&self, position: u32) -> Value {
        match self.memory.value(self.variable_cell(position)) {
            Value::Boxed { block } => self
                .memory
                .element(block, 0)
                .unwrap_or(Value::Uninitialized),
            value => value,
        }
    }

    #[inline]
    pub(crate) fn set_variable(&mut self, position: u32, value: Value) {
        let cell = self.variable_cell(position);
        if let Value::Boxed { block } = self.memory.value(cell) {
            self.memory.set_element(block, 0, value).unwrap_or_default();
        } else {
            self.memory.set_value(cell, value);
        }
    }

    fn invoke(&mut self, host: &mut dyn Host) -> Result<()> {
        let slot = self.slot_operand(HEAD);
        match self.memory.object(slot) {
            Value::InterfaceQuery => {
                let answer = self.query_interface(self.operand(ARGUMENTS), host)?;
                self.finish(answer)
            }
            Value::Method {
                flags,
                depth,
                owner,
                start,
                end,
            } => {
                let flags = MethodFlags::from_bits(flags);
                let level = self.control.level;
                if flags.is_serialized {
                    self.enter_serialized(slot, flags.level, depth, owner)?;
                }
                self.claim_arguments();
                self.enter_frame(slot, level);
                self.registers.position = start;
                self.record.limit = end;
                Ok(())
            }
            _ => Err(Error::StaleHandle),
        }
    }

    fn claim_arguments(&mut self) {
        for position in ARGUMENTS..self.operand_count() {
            self.memory.claim(self.operand(position));
        }
    }

    pub(crate) fn enter_frame(&mut self, scope: Slot, level: u8) {
        while self.registers.top < self.registers.base.wrapping_add(1).wrapping_add(CONTEXT) {
            self.push(Value::Uninitialized);
        }
        self.push(Value::Context {
            level,
            slot: self.registers.scope,
            frame: self.registers.frame,
            position: self.registers.position,
        });
        self.push(Value::Owner {
            first: Slot::NONE,
            since: self.memory.latest_identity(),
        });
        self.push(self.result);
        self.result = Value::Integer { value: 0 };
        self.registers.scope = scope;
        self.registers.frame = self.registers.base;
        self.record.signature = Operation::Else.signature();
        self.record.stage = 1;
    }

    pub(crate) fn leave_frame(&mut self) {
        if let Value::Context {
            level,
            slot,
            frame,
            position,
        } = self.operand(CONTEXT)
        {
            self.registers.scope = slot;
            self.registers.frame = frame;
            self.registers.position = position;
            self.control.level = level;
        }
        self.result = self.operand(RESULT);
    }

    pub(crate) fn activation(&self) -> Activity {
        if self.registers.frame == self.registers.base {
            self.record.activity
        } else {
            self.record_at(self.registers.frame).activity
        }
    }

    pub(crate) fn return_value(&mut self, host: &mut dyn Host) -> Result<()> {
        let value = self.operand(0);
        self.registers.base = self.registers.frame;
        self.load_record();
        if self.record.activity == Activity::Definition {
            self.finish_definition(host)
        } else {
            self.finish_method(value)
        }
    }

    fn finish_method(&mut self, value: Value) -> Result<()> {
        self.leave_method();
        self.finish(value)
    }

    fn leave_method(&mut self) {
        if let Value::Owner { first, .. } = self.operand(OWNER)
            && first != Slot::NONE
        {
            self.memory.remove_owned(first);
            self.wake_waiters();
        }
        self.leave_frame();
        self.leave_serialized(self.slot_operand(HEAD));
    }

    pub(crate) fn unwind(&mut self, host: &mut dyn Host) {
        let is_entered = self.record.stage != 0;
        match self.record.activity {
            Activity::Invocation if is_entered => self.leave_method(),
            Activity::Transfer if is_entered => self.abandon_transfer(host),
            Activity::Definition => self.withdraw_definition(self.block_operand(HEAD)),
            Activity::Initialization if is_entered => self.conclude_start(false),
            Activity::Operation(Operation::Load | Operation::LoadTable) | Activity::Commitment => {
                self.abandon_loading(host);
            }
            _ => {}
        }
        self.pop();
    }
}

fn variable_position(byte: u8) -> Option<u32> {
    let (first, start) = match byte {
        FIRST_LOCAL..=LAST_LOCAL => (FIRST_LOCAL, LOCALS),
        FIRST_ARGUMENT..=LAST_ARGUMENT => (FIRST_ARGUMENT, ARGUMENTS),
        _ => return None,
    };
    Some(start.wrapping_add(byte.wrapping_sub(first).into()))
}

const fn is_evaluating(record: &Record) -> bool {
    match record.signature.first() {
        Some(Argument::Term | Argument::Object | Argument::SuperName | Argument::Target) => true,
        Some(Argument::Terms | Argument::Fields) => record.stage != 0,
        Some(Argument::Elements) => record.stage == COMPUTE,
        _ => false,
    }
}

const fn is_location(value: Value) -> bool {
    value.is_place() || matches!(value, Value::Alias { .. } | Value::Nothing)
}

pub(crate) const fn is_examining(activity: Activity) -> bool {
    matches!(
        activity,
        Activity::Operation(Operation::SizeOf | Operation::ObjectType)
    )
}

const fn wants_value(activity: Activity) -> bool {
    let Activity::Operation(operation) = activity else {
        return false;
    };
    !matches!(
        operation,
        Operation::Name
            | Operation::Store
            | Operation::CopyObject
            | Operation::Return
            | Operation::Dereference
    )
}
