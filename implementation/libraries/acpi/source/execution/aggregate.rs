// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Buffers and packages under construction: initializers become blocks, names stay names.

use crate::bytecode::token::Token;
use crate::foundation::error::{Error, Result};
use crate::machine::memory::{Memory, index, offset};
use crate::machine::state::Machine;
use crate::machine::value::Value;

const PACKAGE: u32 = 0;
const POSITION: u32 = 1;
const ELEMENT: u32 = 2;

const START: u8 = 0;
const COLLECT: u8 = 1;
pub(crate) const COMPUTE: u8 = 2;

impl Machine<'_> {
    pub(crate) fn finish_buffer(&mut self) -> Result<()> {
        let size = usize::try_from(self.integer(0)?).map_err(|_| Error::MemoryExhausted)?;
        let start = index(self.registers.position);
        let length = index(self.record.limit).saturating_sub(start);
        let block = self.memory.allocate_bytes(size.max(length))?;
        self.memory.copy(start, Memory::start(block), length);
        self.registers.position = self.record.limit;
        self.finish(Value::Buffer { block })
    }

    pub(crate) fn continue_package(&mut self) -> Result<()> {
        if self.record.stage == START {
            return self.open_package();
        }
        if self.operand_count() > ELEMENT {
            self.append_element(self.operand(ELEMENT))?;
            self.truncate(ELEMENT);
        }
        if self.registers.position >= self.record.limit {
            return self.finish(self.operand(PACKAGE));
        }
        let position = self.registers.position;
        let mut reader = self.reader();
        let token = reader.read::<Token<'_>>()?;
        let next = offset(reader.position());
        let element = match token {
            Token::Integer(value) => Value::Integer {
                value: value & self.integer_mask,
            },
            Token::String(text) => {
                let length = text.length();
                Value::String {
                    block: self.copy_text(next, length)?,
                }
            }
            Token::Name(path) => {
                let mut effort = 0;
                let slot = self.registers.scope;
                let found = self.memory.resolve(slot, &path, &mut effort);
                self.memory.charge(effort);
                found.map_or(Value::UnresolvedName { slot, position }, |slot| {
                    Value::Alias { slot }
                })
            }
            _ => {
                self.record.stage = COMPUTE;
                return Ok(());
            }
        };
        self.registers.position = next;
        self.append_element(element)
    }

    pub(crate) fn deliver_element(&mut self, value: Value) {
        self.push(value);
        self.record.stage = COLLECT;
    }

    fn open_package(&mut self) -> Result<()> {
        let count = usize::try_from(self.integer(0)?).map_err(|_| Error::MemoryExhausted)?;
        let block = self.memory.allocate_values(count)?;
        self.truncate(0);
        self.push(Value::Package { block });
        self.push(Value::Position { position: 0 });
        self.record.stage = COLLECT;
        Ok(())
    }

    fn append_element(&mut self, value: Value) -> Result<()> {
        let block = self.block_operand(PACKAGE);
        let position = self.position_operand(POSITION);
        if index(position) < self.memory.count(block) {
            let element = self.memory.own(value)?;
            self.memory.set_element(block, index(position), element)?;
        }
        self.set_operand(
            POSITION,
            Value::Position {
                position: position.saturating_add(1),
            },
        );
        Ok(())
    }
}
