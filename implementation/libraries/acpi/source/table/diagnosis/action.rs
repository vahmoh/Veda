// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The steps that tables of actions share: each one reads or writes a single register.

use crate::foundation::address::GenericAddress;
use crate::foundation::bits::bits;
use crate::foundation::error::Result;
use crate::foundation::layout::Layout;
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step<Action, Instruction> {
    pub action: Action,
    pub instruction: Instruction,
    pub flags: StepFlags,
    pub register: GenericAddress,
    pub value: u64,
    pub mask: u64,
}

bits! {
    pub struct StepFlags: u8 {
        is_register_preserved: bool = 0,
    }
}

impl<'data, Action: Layout<'data>, Instruction: Layout<'data>> Layout<'data>
    for Step<Action, Instruction>
{
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let mut ahead = reader.clone();
        let action = ahead.read()?;
        let instruction = ahead.read()?;
        let flags = ahead.read()?;
        ahead.skip(1)?;
        let step = Self {
            action,
            instruction,
            flags,
            register: ahead.read()?,
            value: ahead.read()?,
            mask: ahead.read()?,
        };
        *reader = ahead;
        Ok(step)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&self.action)?;
        writer.write(&self.instruction)?;
        writer.write(&self.flags)?;
        writer.fill(0, 1)?;
        writer.write(&self.register)?;
        writer.write(&self.value)?;
        writer.write(&self.mask)
    }
}
