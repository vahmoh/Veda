// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The entries of field lists: named units, gaps, access changes and connections.

use crate::bytecode::attribute::{AccessAttribute, AccessType};
use crate::bytecode::length::PackageLength;
use crate::bytecode::operation::Operation;
use crate::bytecode::token::Token;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::name::{Path, Segment};
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;

const GAP: u8 = 0x00;
const ACCESS: u8 = 0x01;
const CONNECTION: u8 = 0x02;
const EXTENDED_ACCESS: u8 = 0x03;

const KIND_MASK: u8 = 0x0F;
const PROTOCOL_SHIFT: u32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldEntry<'code> {
    Unit {
        name: Segment,
        bits: u32,
    },
    Gap {
        bits: u32,
    },
    Access {
        kind: AccessType,
        attribute: AccessAttribute,
        length: u8,
    },
    Connection(Path<'code>),
    Descriptor(&'code [u8]),
}

impl<'code> Layout<'code> for FieldEntry<'code> {
    fn decode(reader: &mut Reader<'code>) -> Result<Self> {
        let mut ahead = reader.clone();
        let entry = match ahead.read::<u8>()? {
            GAP => Self::Gap {
                bits: ahead.read::<PackageLength>()?.value(),
            },
            ACCESS => {
                let [kind, attribute] = ahead.array()?;
                let (attribute, length) = match kind.wrapping_shr(PROTOCOL_SHIFT) {
                    0 => (attribute.into(), 0),
                    1 => (AccessAttribute::Bytes, attribute),
                    2 => (AccessAttribute::RawBytes, attribute),
                    _ => (AccessAttribute::RawProcessBytes, attribute),
                };
                Self::Access {
                    kind: (kind & KIND_MASK).into(),
                    attribute,
                    length,
                }
            }
            EXTENDED_ACCESS => {
                let [kind, attribute, length] = ahead.array()?;
                Self::Access {
                    kind: (kind & KIND_MASK).into(),
                    attribute: attribute.into(),
                    length,
                }
            }
            CONNECTION => decode_connection(&mut ahead)?,
            _ => {
                ahead = reader.clone();
                Self::Unit {
                    name: ahead.read()?,
                    bits: ahead.read::<PackageLength>()?.value(),
                }
            }
        };
        *reader = ahead;
        Ok(entry)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::Access { kind, .. } if u8::from(*kind) > KIND_MASK => Err(Error::ValueOutOfRange),
            Self::Unit { name, bits } => {
                writer.write(name)?;
                writer.write(&PackageLength::new(*bits)?)
            }
            Self::Gap { bits } => {
                writer.write(&GAP)?;
                writer.write(&PackageLength::new(*bits)?)
            }
            Self::Access {
                kind,
                attribute,
                length: 0,
            } => writer.append(&[ACCESS, (*kind).into(), (*attribute).into()]),
            Self::Access {
                kind,
                attribute,
                length,
            } => writer.append(&[
                EXTENDED_ACCESS,
                (*kind).into(),
                (*attribute).into(),
                *length,
            ]),
            Self::Connection(path) => {
                writer.write(&CONNECTION)?;
                writer.write(path)
            }
            Self::Descriptor(bytes) => {
                writer.write(&CONNECTION)?;
                encode_buffer(bytes, writer)
            }
        }
    }
}

fn decode_connection<'code>(reader: &mut Reader<'code>) -> Result<FieldEntry<'code>> {
    let invalid = reader.invalid_structure();
    match reader.read::<Token<'code>>()? {
        Token::Name(path) => Ok(FieldEntry::Connection(path)),
        Token::Operation(Operation::Buffer) => {
            let mut content = PackageLength::open(reader)?;
            match content.read::<Token<'code>>()? {
                Token::Integer(_) => Ok(FieldEntry::Descriptor(content.rest())),
                _ => Err(invalid),
            }
        }
        _ => Err(invalid),
    }
}

pub(crate) fn encode_buffer(bytes: &[u8], writer: &mut Writer<'_>) -> Result<()> {
    writer.write(&Token::Operation(Operation::Buffer))?;
    let start = writer.position();
    let length = u64::try_from(bytes.len())?;
    writer.write(&Token::Integer(length))?;
    writer.append(bytes)?;
    enclose(start, writer)
}

pub(crate) fn enclose(start: usize, writer: &mut Writer<'_>) -> Result<()> {
    let length = PackageLength::enclosing(writer.position().saturating_sub(start))?;
    let mut memory = [0; size_of::<u32>()];
    let mut field = Writer::new(&mut memory);
    field.write(&length)?;
    writer.insert(start, field.finish())
}
