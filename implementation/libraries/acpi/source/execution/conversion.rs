// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Conversions between integers, strings and buffers: the implicit rules and the explicit operators.

use core::cmp::Ordering;
use core::fmt::Write;

use crate::foundation::error::{Error, Result};
use crate::foundation::numeral::{digit, fitting, split_radix};
use crate::foundation::slice::{copy, padded};
use crate::foundation::writer::Writer;
use crate::machine::memory::Memory;
use crate::machine::object::ObjectType;
use crate::machine::state::Machine;
use crate::machine::value::{Block, Value};

const LONGEST_NUMBER: usize = 20;
const WIDEST_BYTE: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notation {
    Plain,
    Prefixed,
    Decimal,
}

impl Notation {
    const fn separator(self) -> u8 {
        match self {
            Self::Plain => b' ',
            Self::Prefixed | Self::Decimal => b',',
        }
    }

    const fn spell(self, byte: u8) -> ([u8; WIDEST_BYTE], usize) {
        let (high, low) = (digit(byte.wrapping_shr(4)), digit(byte & 0x0F));
        match self {
            Self::Plain => ([high, low, 0, 0], 2),
            Self::Prefixed => ([b'0', b'x', high, low], 4),
            Self::Decimal => {
                let (hundreds, tens, ones) =
                    (digit(byte / 100), digit(byte / 10 % 10), digit(byte % 10));
                match byte {
                    0..=9 => ([ones, 0, 0, 0], 1),
                    10..=99 => ([tens, ones, 0, 0], 2),
                    _ => ([hundreds, tens, ones, 0], 3),
                }
            }
        }
    }
}

impl Machine<'_> {
    #[inline]
    pub(crate) fn integer(&mut self, operand: u32) -> Result<u64> {
        match self.operand(operand) {
            Value::Integer { value } => Ok(value),
            value => self.convert_to_integer(value),
        }
    }

    pub(crate) const fn integer_width(&self) -> usize {
        if self.integer_mask == u64::MAX { 8 } else { 4 }
    }

    #[inline(never)]
    pub(crate) fn convert_to_integer(&mut self, value: Value) -> Result<u64> {
        match value {
            Value::Integer { value } => Ok(value),
            Value::Definition { .. } => Ok(self.integer_mask),
            Value::Buffer { block } => {
                Ok(u64::from_le_bytes(padded(self.memory.bytes(block))) & self.integer_mask)
            }
            Value::String { block } => Ok(self.read_number(block, Some(16)).0),
            _ => Err(Error::UnexpectedType),
        }
    }

    pub(crate) fn parse_integer(&mut self, value: Value) -> Result<(u64, bool)> {
        match value {
            Value::String { block } => Ok(self.read_number(block, None)),
            Value::Buffer { block } if self.memory.length(block) == 0 => Ok((0, false)),
            _ => Ok((self.convert_to_integer(value)?, true)),
        }
    }

    fn read_number(&mut self, text: Block, radix: Option<u32>) -> (u64, bool) {
        self.memory.charge(self.memory.length(text).wrapping_shr(4));
        let text = self.memory.bytes(text).trim_ascii();
        let (digits, spelled) = split_radix(text);
        fitting(digits, radix.unwrap_or(spelled), self.integer_mask)
    }

    pub(crate) fn convert_to_buffer(&mut self, value: Value) -> Result<Block> {
        match value {
            Value::Buffer { block } => Ok(block),
            Value::String { block: source } => {
                let length = self.memory.length(source);
                let terminated = if length == 0 {
                    0
                } else {
                    length.saturating_add(1)
                };
                let block = self.memory.allocate_bytes(terminated)?;
                self.memory
                    .copy(Memory::start(source), Memory::start(block), length);
                Ok(block)
            }
            _ => {
                let bytes = self.convert_to_integer(value)?.to_le_bytes();
                let bytes = bytes.get(..self.integer_width()).unwrap_or(&bytes);
                self.memory.allocate_from(bytes)
            }
        }
    }

    pub(crate) fn convert_to_string(&mut self, value: Value) -> Result<Block> {
        match value {
            Value::String { block } => Ok(block),
            Value::Buffer { block } => self.spell_bytes(block, Notation::Plain),
            _ => {
                let value = self.convert_to_integer(value)?;
                let width = self.integer_width().saturating_mul(2);
                self.print(format_args!("{value:0width$X}"))
            }
        }
    }

    pub(crate) fn spell(&mut self, value: Value, notation: Notation) -> Result<Block> {
        match value {
            Value::String { block } => Ok(block),
            Value::Buffer { block } => self.spell_bytes(block, notation),
            _ => {
                let value = self.convert_to_integer(value)?;
                if notation == Notation::Decimal {
                    self.print(format_args!("{value}"))
                } else {
                    self.print(format_args!("0x{value:X}"))
                }
            }
        }
    }

    fn print(&mut self, text: core::fmt::Arguments<'_>) -> Result<Block> {
        let mut memory = [0; LONGEST_NUMBER];
        let mut writer = Writer::new(&mut memory);
        writer
            .write_fmt(text)
            .map_err(|_| Error::InsufficientSpace)?;
        self.memory.allocate_from(writer.written())
    }

    fn spell_bytes(&mut self, source: Block, notation: Notation) -> Result<Block> {
        let bytes = self.memory.bytes(source);
        let digits = bytes
            .iter()
            .map(|byte| notation.spell(*byte).1)
            .fold(0, usize::saturating_add);
        let length = digits.saturating_add(bytes.len().saturating_sub(1));
        let block = self.memory.allocate_bytes(length)?;
        let mut position = 0;
        for index in 0..self.memory.length(source) {
            let (text, width) = notation.spell(
                self.memory
                    .byte(Memory::start(source).saturating_add(index)),
            );
            let target = self.memory.bytes_mut(block);
            if index != 0 {
                if let Some(separator) = target.get_mut(position) {
                    *separator = notation.separator();
                }
                position = position.saturating_add(1);
            }
            let digits = text.get(..width).unwrap_or_default();
            copy(digits, target.get_mut(position..).unwrap_or_default());
            position = position.saturating_add(width);
        }
        Ok(block)
    }

    pub(crate) fn describe_type(&mut self, value: Value) -> Result<Value> {
        match value {
            Value::Integer { .. }
            | Value::String { .. }
            | Value::Buffer { .. }
            | Value::Definition { .. } => Ok(value),
            _ => {
                let object = self.examine(value)?;
                let description = ObjectType::of(object).description();
                Ok(Value::String {
                    block: self.memory.allocate_from(description.as_bytes())?,
                })
            }
        }
    }

    pub(crate) fn compare(&mut self, left: Value, right: Value) -> Result<Ordering> {
        let (first, second) = match left {
            Value::String { block } => (block, self.convert_to_string(right)?),
            Value::Buffer { block } => (block, self.convert_to_buffer(right)?),
            _ => {
                let left = self.convert_to_integer(left)?;
                return Ok(left.cmp(&self.convert_to_integer(right)?));
            }
        };
        self.memory
            .charge(self.memory.length(first).wrapping_shr(4));
        Ok(self.memory.bytes(first).cmp(self.memory.bytes(second)))
    }
}
