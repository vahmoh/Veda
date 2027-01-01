// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The operators: arithmetic, logic and the manipulation of strings, buffers and packages.

use core::cmp::Ordering;

use crate::bytecode::arithmetic::evaluate;
use crate::bytecode::attribute::MatchOperator;
use crate::bytecode::operation::Operation;
use crate::execution::conversion::Notation;
use crate::execution::storage::Storage;
use crate::foundation::decimal::{from_coded_decimal, to_coded_decimal};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::size;
use crate::foundation::slice;
use crate::machine::host::{Direction, Host};
use crate::machine::memory::{Memory, offset};
use crate::machine::object::ObjectType;
use crate::machine::state::Machine;
use crate::machine::value::{Block, Value};
use crate::resource::template;

impl Machine<'_> {
    #[inline]
    pub(crate) fn operate(&mut self, operation: Operation, host: &mut dyn Host) -> Result<()> {
        match operation {
            Operation::Store => {
                self.conclude(self.operand(0), self.operand(1), Storage::Converting, host)
            }
            Operation::Add
            | Operation::Subtract
            | Operation::Multiply
            | Operation::Modulo
            | Operation::And
            | Operation::NotAnd
            | Operation::Or
            | Operation::NotOr
            | Operation::ExclusiveOr
            | Operation::ShiftLeft
            | Operation::ShiftRight => {
                let operands = [self.integer(0)?, self.integer(1)?];
                let result = self.calculate(operation, operands)?;
                self.conclude(result, self.operand(2), Storage::Converting, host)
            }
            Operation::Not | Operation::FindSetLeftBit | Operation::FindSetRightBit => {
                let operands = [self.integer(0)?, 0];
                let result = self.calculate(operation, operands)?;
                self.conclude(result, self.operand(1), Storage::Converting, host)
            }
            Operation::Divide => {
                let operands = [self.integer(0)?, self.integer(1)?];
                let quotient = self.calculate(Operation::Divide, operands)?;
                let remainder = self.calculate(Operation::Modulo, operands)?;
                self.conclude_pair(
                    (quotient, self.operand(3)),
                    (remainder, self.operand(2)),
                    host,
                )
            }
            Operation::Increment => self.adjust(Operation::Add, host),
            Operation::Decrement => self.adjust(Operation::Subtract, host),
            Operation::LogicalAnd | Operation::LogicalOr => {
                let operands = [self.integer(0)?, self.integer(1)?];
                let result = self.calculate(operation, operands)?;
                self.finish(result)
            }
            Operation::LogicalNot => {
                let operands = [self.integer(0)?, 0];
                let result = self.calculate(operation, operands)?;
                self.finish(result)
            }
            Operation::LogicalEqual | Operation::LogicalGreater | Operation::LogicalLess => {
                let operands = self.comparable_operands()?;
                let result = self.calculate(operation, operands)?;
                self.finish(result)
            }
            Operation::Return => self.return_value(host),
            Operation::Break => self.leave_loop(false),
            Operation::Continue => self.leave_loop(true),
            Operation::NoOperation | Operation::External => self.finish(Value::Nothing),
            Operation::Index => self.index_object(host),
            Operation::Dereference => self.dereference(),
            _ => self.attempt(host),
        }
    }

    pub(crate) fn operate_rarely(
        &mut self,
        operation: Operation,
        host: &mut dyn Host,
    ) -> Result<()> {
        match operation {
            Operation::Concatenate => self.concatenate(host),
            Operation::ConcatenateResources => self.concatenate_resources(host),
            Operation::Middle => self.take_middle(host),
            Operation::Match => self.find_match(),
            Operation::SizeOf => self.measure(),
            Operation::ToBuffer => {
                let block = self.convert_to_buffer(self.operand(0))?;
                self.conclude(
                    Value::Buffer { block },
                    self.operand(1),
                    Storage::Replacing,
                    host,
                )
            }
            Operation::ToInteger => {
                let (value, is_sound) = self.parse_integer(self.operand(0))?;
                let fault = (!is_sound).then(|| self.describe_fault(Error::ValueOutOfRange));
                self.conclude(
                    Value::Integer { value },
                    self.operand(1),
                    Storage::Replacing,
                    host,
                )?;
                if let Some(fault) = fault {
                    host.diagnose(fault);
                }
                Ok(())
            }
            Operation::ToString => self.take_string(host),
            Operation::ToDecimalString => self.write_digits(Notation::Decimal, host),
            Operation::ToHexadecimalString => self.write_digits(Notation::Prefixed, host),
            Operation::FromBinaryCodedDecimal => self.convert_decimal(from_coded_decimal, host),
            Operation::ToBinaryCodedDecimal => self.convert_decimal(to_coded_decimal, host),
            Operation::CopyObject => {
                self.conclude(self.operand(0), self.operand(1), Storage::Replacing, host)
            }
            Operation::ReferenceOf => self.take_reference(),
            Operation::ConditionalReferenceOf => self.take_reference_if_present(host),
            Operation::ObjectType => {
                let object = self.examine(self.operand(0))?;
                self.finish(Value::Integer {
                    value: u8::from(ObjectType::of(object)).into(),
                })
            }
            Operation::Notify => self.notify(host),
            Operation::BreakPoint => {
                host.breakpoint();
                self.finish(Value::Nothing)
            }
            Operation::Timer => {
                let value = host.time() & self.integer_mask;
                self.finish(Value::Integer { value })
            }
            Operation::Fatal => {
                let (kind, code) = (self.integer(0)?.to_le_bytes(), self.integer(1)?);
                host.fatal(
                    kind[0],
                    u32::try_from(code).unwrap_or(u32::MAX),
                    self.integer(2)?,
                );
                self.finish(Value::Nothing)
            }
            Operation::Load | Operation::LoadTable | Operation::Unload => {
                self.manage_tables(operation, host)
            }
            Operation::Stall
            | Operation::Sleep
            | Operation::Acquire
            | Operation::Release
            | Operation::Signal
            | Operation::Wait
            | Operation::Reset => self.synchronize(operation, host),
            _ => self.declare_object(operation, host),
        }
    }

    #[inline]
    fn calculate(&self, operation: Operation, operands: [u64; 2]) -> Result<Value> {
        let value = evaluate(operation, operands).ok_or(Error::InvalidInstruction)??;
        Ok(Value::Integer {
            value: value & self.integer_mask,
        })
    }

    #[inline]
    fn comparable_operands(&mut self) -> Result<[u64; 2]> {
        let (left, right) = (self.operand(0), self.operand(1));
        if let (Value::Integer { value: left }, Value::Integer { value: right }) = (left, right) {
            return Ok([left, right]);
        }
        let order = self.compare(left, right)?;
        Ok([order.is_gt().into(), order.is_lt().into()])
    }

    fn adjust(&mut self, operation: Operation, host: &mut dyn Host) -> Result<()> {
        let target = self.operand(0);
        let content = if self.operand_count() == 1 {
            self.referent(target)?
        } else {
            self.operand(1)
        };
        if content.is_reference() {
            let target = self.final_target(content)?;
            self.set_operand(0, target);
            return Ok(());
        }
        if matches!(content, Value::FieldUnit { .. }) {
            return self.begin_transfer(content, Direction::Read, Value::Nothing);
        }
        let is_new = matches!(content, Value::Uninitialized);
        let value = if is_new {
            0
        } else {
            self.convert_to_integer(content)?
        };
        let result = self.calculate(operation, [value, 1])?;
        let fault = is_new.then(|| self.describe_fault(Error::UninitializedValue));
        self.conclude(result, target, Storage::Converting, host)?;
        if let Some(fault) = fault {
            host.diagnose(fault);
        }
        Ok(())
    }

    fn convert_decimal(
        &mut self,
        convert: fn(u64) -> Result<u64>,
        host: &mut dyn Host,
    ) -> Result<()> {
        let value = convert(self.integer(0)?)?;
        if value > self.integer_mask {
            return Err(Error::ValueOutOfRange);
        }
        self.conclude(
            Value::Integer { value },
            self.operand(1),
            Storage::Replacing,
            host,
        )
    }

    fn write_digits(&mut self, notation: Notation, host: &mut dyn Host) -> Result<()> {
        let block = self.spell(self.operand(0), notation)?;
        self.conclude(
            Value::String { block },
            self.operand(1),
            Storage::Replacing,
            host,
        )
    }

    fn concatenate(&mut self, host: &mut dyn Host) -> Result<()> {
        let left = self.describe_type(self.operand(0))?;
        let right = self.describe_type(self.operand(1))?;
        let result = match left {
            Value::String { block } => {
                let right = self.convert_to_string(right)?;
                Value::String {
                    block: self.join(block, right)?,
                }
            }
            Value::Buffer { block } => {
                let right = self.convert_to_buffer(right)?;
                Value::Buffer {
                    block: self.join(block, right)?,
                }
            }
            _ => {
                let right = Value::Integer {
                    value: self.convert_to_integer(right)?,
                };
                let (left, right) = (
                    self.convert_to_buffer(left)?,
                    self.convert_to_buffer(right)?,
                );
                Value::Buffer {
                    block: self.join(left, right)?,
                }
            }
        };
        self.conclude(result, self.operand(2), Storage::Converting, host)
    }

    fn join(&mut self, first: Block, second: Block) -> Result<Block> {
        let (length, excess) = (self.memory.length(first), self.memory.length(second));
        let block = self.memory.allocate_bytes(length.saturating_add(excess))?;
        let start = Memory::start(block);
        self.memory.copy(Memory::start(first), start, length);
        self.memory
            .copy(Memory::start(second), start.saturating_add(length), excess);
        Ok(block)
    }

    fn concatenate_resources(&mut self, host: &mut dyn Host) -> Result<()> {
        let (Value::Buffer { block: first }, Value::Buffer { block: second }) =
            (self.operand(0), self.operand(1))
        else {
            return Err(Error::UnexpectedType);
        };
        let length = self.measure_resources(first)?;
        let excess = self.measure_resources(second)?;
        let end = length.saturating_add(excess);
        let block = self
            .memory
            .allocate_bytes(end.saturating_add(template::END.len()))?;
        let start = Memory::start(block);
        self.memory.copy(Memory::start(first), start, length);
        self.memory
            .copy(Memory::start(second), start.saturating_add(length), excess);
        let target = self.memory.bytes_mut(block).get_mut(end..);
        slice::copy(&template::END, target.unwrap_or_default());
        self.conclude(
            Value::Buffer { block },
            self.operand(2),
            Storage::Converting,
            host,
        )
    }

    fn measure_resources(&mut self, template: Block) -> Result<usize> {
        self.memory.charge(self.memory.length(template));
        template::content_length(self.memory.bytes(template))
            .map_err(|_| self.reader().invalid_structure())
    }

    fn take_middle(&mut self, host: &mut dyn Host) -> Result<()> {
        let (source, is_text) = match self.operand(0) {
            Value::String { block } => (block, true),
            value => (self.convert_to_buffer(value)?, false),
        };
        let length = self.memory.length(source);
        let start = size(self.integer(1)?).min(length);
        let count = size(self.integer(2)?).min(length.saturating_sub(start));
        let block = self
            .memory
            .allocate_copy(Memory::start(source).saturating_add(start), count)?;
        let result = if is_text {
            Value::String { block }
        } else {
            Value::Buffer { block }
        };
        self.conclude(result, self.operand(3), Storage::Converting, host)
    }

    fn take_string(&mut self, host: &mut dyn Host) -> Result<()> {
        let source = self.convert_to_buffer(self.operand(0))?;
        let limit = size(self.integer(1)?);
        let bytes = self.memory.bytes(source);
        let length = bytes
            .iter()
            .take(limit)
            .take_while(|byte| **byte != 0)
            .count();
        let block = self.memory.allocate_copy(Memory::start(source), length)?;
        self.conclude(
            Value::String { block },
            self.operand(2),
            Storage::Replacing,
            host,
        )
    }

    fn index_object(&mut self, host: &mut dyn Host) -> Result<()> {
        let position = size(self.integer(1)?);
        let (length, block, is_package) = match self.operand(0) {
            Value::Package { block } => (self.memory.count(block), block, true),
            Value::Buffer { block } | Value::String { block } => {
                (self.memory.length(block), block, false)
            }
            _ => return Err(Error::UnexpectedType),
        };
        if position >= length {
            return Err(Error::IndexOutOfBounds);
        }
        let index = offset(position);
        let reference = if is_package {
            Value::ElementReference { block, index }
        } else {
            Value::ByteReference { block, index }
        };
        self.conclude(reference, self.operand(2), Storage::Converting, host)
    }

    fn measure(&mut self) -> Result<()> {
        let size = match self.examine(self.operand(0))? {
            Value::Integer { .. } => self.integer_width(),
            Value::String { block } | Value::Buffer { block } => self.memory.length(block),
            Value::Package { block } => self.memory.count(block),
            Value::Uninitialized => return Err(Error::UninitializedValue),
            _ => return Err(Error::UnexpectedType),
        };
        self.finish(Value::Integer {
            value: offset(size).into(),
        })
    }

    fn find_match(&mut self) -> Result<()> {
        let Value::Package { block } = self.operand(0) else {
            return Err(Error::UnexpectedType);
        };
        let [first, ..] = self.integer(1)?.to_le_bytes();
        let [second, ..] = self.integer(3)?.to_le_bytes();
        let (left, right) = (self.comparable(2)?, self.comparable(4)?);
        let start = size(self.integer(5)?);
        let count = self.memory.count(block);
        if start >= count {
            return Err(Error::IndexOutOfBounds);
        }
        let mut found = self.integer_mask;
        for position in start..count {
            let element = self
                .memory
                .element(block, position)
                .unwrap_or(Value::Uninitialized);
            let object = self.examine(element).unwrap_or(Value::Uninitialized);
            if self.matches(first, object, left)? && self.matches(second, object, right)? {
                found = offset(position).into();
                break;
            }
        }
        self.finish(Value::Integer { value: found })
    }

    fn comparable(&mut self, operand: u32) -> Result<Value> {
        match self.operand(operand) {
            value @ (Value::String { .. } | Value::Buffer { .. }) => Ok(value),
            _ => Ok(Value::Integer {
                value: self.integer(operand)?,
            }),
        }
    }

    fn matches(&mut self, operator: u8, element: Value, operand: Value) -> Result<bool> {
        let is_satisfied = match MatchOperator::from(operator) {
            MatchOperator::Always => return Ok(true),
            MatchOperator::Equal => Ordering::is_eq,
            MatchOperator::LessOrEqual => Ordering::is_ge,
            MatchOperator::Less => Ordering::is_gt,
            MatchOperator::GreaterOrEqual => Ordering::is_le,
            MatchOperator::Greater => Ordering::is_lt,
            MatchOperator::Unknown(_) => return Err(Error::ValueOutOfRange),
        };
        match self.compare(operand, element) {
            Ok(order) => Ok(is_satisfied(order)),
            Err(Error::MemoryExhausted) => Err(Error::MemoryExhausted),
            Err(_) => Ok(false),
        }
    }
}
