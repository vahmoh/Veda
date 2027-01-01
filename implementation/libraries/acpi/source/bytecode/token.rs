// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The smallest units of machine code: constants, names, variables and operations.

use crate::bytecode::operation::Operation;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::name::Path;
use crate::foundation::reader::Reader;
use crate::foundation::text::Text;
use crate::foundation::writer::Writer;

const ZERO: u8 = 0x00;
const ONE: u8 = 0x01;
const ONES: u8 = 0xFF;
const BYTE: u8 = 0x0A;
const WORD: u8 = 0x0B;
const DOUBLE_WORD: u8 = 0x0C;
pub(crate) const STRING: u8 = 0x0D;
const QUAD_WORD: u8 = 0x0E;
const EXTENDED: u8 = 0x5B;
const REVISION: u8 = 0x30;
const DEBUG: u8 = 0x31;
pub(crate) const FIRST_LOCAL: u8 = 0x60;
pub(crate) const LAST_LOCAL: u8 = 0x67;
pub(crate) const FIRST_ARGUMENT: u8 = 0x68;
pub(crate) const LAST_ARGUMENT: u8 = 0x6E;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token<'code> {
    Integer(u64),
    String(Text<'code>),
    Name(Path<'code>),
    Local(u8),
    Argument(u8),
    Revision,
    Debug,
    Operation(Operation),
}

impl<'code> Layout<'code> for Token<'code> {
    #[inline]
    fn decode(reader: &mut Reader<'code>) -> Result<Self> {
        let mut ahead = reader.clone();
        let token = match ahead.read()? {
            byte @ FIRST_LOCAL..=LAST_LOCAL => Self::Local(byte.wrapping_sub(FIRST_LOCAL)),
            byte @ FIRST_ARGUMENT..=LAST_ARGUMENT => {
                Self::Argument(byte.wrapping_sub(FIRST_ARGUMENT))
            }
            ZERO => Self::Integer(0),
            ONE => Self::Integer(1),
            _ => return Self::decode_longer(reader),
        };
        *reader = ahead;
        Ok(token)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        match *self {
            Self::Integer(value) => encode_integer(value, writer),
            Self::String(text) => {
                writer.write(&STRING)?;
                writer.write(&text)
            }
            Self::Name(path) => writer.write(&path),
            Self::Local(index @ 0..=7) => writer.write(&FIRST_LOCAL.wrapping_add(index)),
            Self::Argument(index @ 0..=6) => writer.write(&FIRST_ARGUMENT.wrapping_add(index)),
            Self::Local(_) | Self::Argument(_) => Err(Error::ValueOutOfRange),
            Self::Revision => writer.append(&[EXTENDED, REVISION]),
            Self::Debug => writer.append(&[EXTENDED, DEBUG]),
            Self::Operation(operation) => match operation.encoding().to_be_bytes() {
                [0, primary] => writer.write(&primary),
                extended => writer.append(&extended),
            },
        }
    }
}

impl<'code> Token<'code> {
    fn decode_longer(reader: &mut Reader<'code>) -> Result<Self> {
        let mut ahead = reader.clone();
        let token = match ahead.read()? {
            ONES => Self::Integer(u64::MAX),
            BYTE => Self::Integer(ahead.read::<u8>()?.into()),
            WORD => Self::Integer(ahead.read::<u16>()?.into()),
            DOUBLE_WORD => Self::Integer(ahead.read::<u32>()?.into()),
            QUAD_WORD => Self::Integer(ahead.read()?),
            STRING => {
                let text = Text::new(ahead.remaining()).until_terminator();
                ahead.skip(text.length().saturating_add(1))?;
                Self::String(text)
            }
            EXTENDED => match ahead.read()? {
                REVISION => Self::Revision,
                DEBUG => Self::Debug,
                byte => Self::operation(u16::from_be_bytes([EXTENDED, byte]), reader)?,
            },
            byte if Path::starts_with(byte) => {
                ahead = reader.clone();
                Self::Name(ahead.read()?)
            }
            byte => Self::operation(byte.into(), reader)?,
        };
        *reader = ahead;
        Ok(token)
    }

    fn operation(encoding: u16, reader: &Reader<'_>) -> Result<Self> {
        Operation::from_encoding(encoding)
            .map(Self::Operation)
            .ok_or_else(|| reader.invalid_structure())
    }
}

fn encode_integer(value: u64, writer: &mut Writer<'_>) -> Result<()> {
    match value {
        0 => writer.write(&ZERO),
        1 => writer.write(&ONE),
        u64::MAX => writer.write(&ONES),
        _ => {
            let (prefix, width) = match value {
                2..=0xFF => (BYTE, 1),
                0x100..=0xFFFF => (WORD, 2),
                0x1_0000..=0xFFFF_FFFF => (DOUBLE_WORD, 4),
                _ => (QUAD_WORD, 8),
            };
            writer.write(&prefix)?;
            writer.append(value.to_le_bytes().get(..width).unwrap_or_default())
        }
    }
}
