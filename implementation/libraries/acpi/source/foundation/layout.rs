// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The contracts of the wire format: what a value looks like, and what selects it.

use core::net::Ipv6Addr;

use crate::foundation::error::{Error, Result};
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;

const LARGEST_PATCH: usize = 64;

pub trait Layout<'data>: Sized {
    fn decode(reader: &mut Reader<'data>) -> Result<Self>;

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()>;

    fn is_absent(&self) -> bool {
        false
    }
}

pub(crate) trait Selected<'data>: Sized {
    fn selector(&self) -> Result<u64>;

    fn decode_selected(reader: &mut Reader<'data>, selector: u64) -> Result<Self>;

    fn encode_selected(&self, writer: &mut Writer<'_>) -> Result<()>;
}

macro_rules! integers {
    ($($integer:ty)*) => {
        $(
            impl Layout<'_> for $integer {
                #[inline]
                fn decode(reader: &mut Reader<'_>) -> Result<Self> {
                    reader.array().map(Self::from_le_bytes)
                }

                fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
                    writer.append(&self.to_le_bytes())
                }
            }
        )*
    };
}

integers!(u8 u16 u32 u64 i16);

macro_rules! arrays {
    ($($integer:ty)*) => {
        $(
            impl<const LENGTH: usize> Layout<'_> for [$integer; LENGTH] {
                fn decode(reader: &mut Reader<'_>) -> Result<Self> {
                    let mut values = [0; LENGTH];
                    for value in &mut values {
                        *value = reader.read()?;
                    }
                    Ok(values)
                }

                fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
                    self.iter().try_for_each(|value| writer.write(value))
                }
            }
        )*
    };
}

arrays!(u16 u32 u64);

impl Layout<'_> for bool {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        reader.read::<u8>().map(|value| value != 0)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&u8::from(*self))
    }
}

impl Layout<'_> for () {
    fn decode(_: &mut Reader<'_>) -> Result<Self> {
        Ok(())
    }

    fn encode(&self, _: &mut Writer<'_>) -> Result<()> {
        Ok(())
    }
}

impl Layout<'_> for Ipv6Addr {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        reader.array::<16>().map(Self::from)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.append(&self.octets())
    }
}

impl<const LENGTH: usize> Layout<'_> for [u8; LENGTH] {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        reader.array()
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.append(self)
    }
}

impl<'data> Layout<'data> for &'data [u8] {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        Ok(reader.rest())
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.append(self)
    }
}

impl<'data, Value: Layout<'data>> Layout<'data> for Option<Value> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        if reader.is_empty() {
            Ok(None)
        } else {
            reader.read().map(Some)
        }
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        self.as_ref().map_or(Ok(()), |value| writer.write(value))
    }

    fn is_absent(&self) -> bool {
        self.is_none()
    }
}

impl<'data> Selected<'data> for &'data [u8] {
    fn selector(&self) -> Result<u64> {
        Ok(self.len().try_into()?)
    }

    fn decode_selected(reader: &mut Reader<'data>, selector: u64) -> Result<Self> {
        reader.take(size(selector))
    }

    fn encode_selected(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.append(self)
    }
}

pub(crate) fn length<'data>(value: &impl Layout<'data>) -> Result<usize> {
    let mut writer = Writer::outlining(0);
    writer.write(value)?;
    Ok(writer.position())
}

pub(crate) fn measure<Length: TryFrom<usize>>(length: usize) -> Result<Length> {
    Length::try_from(length).map_err(|_| Error::ValueOutOfRange)
}

pub(crate) fn size(length: impl TryInto<usize>) -> usize {
    length.try_into().unwrap_or(usize::MAX)
}

pub(crate) fn wide(length: usize) -> u64 {
    length.try_into().unwrap_or(u64::MAX)
}

pub(crate) fn narrow(length: usize) -> u32 {
    length.try_into().unwrap_or(u32::MAX)
}

pub(crate) fn patch<'data>(
    writer: &mut Writer<'_>,
    position: usize,
    value: &impl Layout<'data>,
) -> Result<()> {
    let mut memory = [0; LARGEST_PATCH];
    let mut field = Writer::new(&mut memory);
    field.write(value)?;
    writer.overwrite(position, field.finish())
}
