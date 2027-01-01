// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Describes structures of several kinds declaratively, wherever their kind is stored.

use core::marker::PhantomData;

use crate::foundation::bits::Bits;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{Layout, measure, patch, size};
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;

macro_rules! variants {
    ($visibility:vis enum $name:ident<$lifetime:lifetime> {
        $first:ident($default:ty) = $initial:literal,
        $($variant:ident($content:ty) = $kind:literal,)*
    }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        $visibility enum $name<$lifetime> {
            $first($default),
            $($variant($content),)*
            Unknown { kind: u32, data: &$lifetime [u8] },
        }

        impl Default for $name<'_> {
            fn default() -> Self {
                Self::$first(Default::default())
            }
        }

        impl<$lifetime> $crate::foundation::layout::Selected<$lifetime> for $name<$lifetime> {
            fn selector(&self) -> $crate::foundation::error::Result<u64> {
                Ok(match self {
                    Self::$first(_) => $initial,
                    $(Self::$variant(_) => $kind,)*
                    Self::Unknown { kind, .. } => (*kind).into(),
                })
            }

            fn decode_selected(
                reader: &mut $crate::foundation::reader::Reader<$lifetime>,
                selector: u64,
            ) -> $crate::foundation::error::Result<Self> {
                match selector {
                    $initial => reader.read().map(Self::$first),
                    $($kind => reader.read().map(Self::$variant),)*
                    _ => Ok(Self::Unknown {
                        kind: $crate::foundation::bits::Bits::unpack(selector),
                        data: reader.rest(),
                    }),
                }
            }

            fn encode_selected(
                &self,
                writer: &mut $crate::foundation::writer::Writer<'_>,
            ) -> $crate::foundation::error::Result<()> {
                match self {
                    Self::$first(content) => writer.write(content),
                    $(Self::$variant(content) => writer.write(content),)*
                    Self::Unknown { data, .. } => writer.append(data),
                }
            }
        }
    };
}
pub(crate) use variants;

macro_rules! tagged {
    ($visibility:vis enum $name:ident<$lifetime:lifetime> in $frame:ty { $($variant:tt)* }) => {
        $crate::foundation::variant::variants! {
            $visibility enum $name<$lifetime> { $($variant)* }
        }

        impl<$lifetime> $crate::foundation::layout::Layout<$lifetime> for $name<$lifetime> {
            fn decode(
                reader: &mut $crate::foundation::reader::Reader<$lifetime>,
            ) -> $crate::foundation::error::Result<Self> {
                let (kind, mut content) = <$frame>::open(reader)?;
                $crate::foundation::layout::Selected::decode_selected(&mut content, kind)
            }

            fn encode(
                &self,
                writer: &mut $crate::foundation::writer::Writer<'_>,
            ) -> $crate::foundation::error::Result<()> {
                let start = writer.position();
                $crate::foundation::layout::Selected::encode_selected(self, writer)?;
                let kind = $crate::foundation::layout::Selected::selector(self)?;
                <$frame>::close(writer, start, kind)
            }
        }
    };
}
pub(crate) use tagged;

#[derive(Debug)]
pub(crate) struct Frame<Kind, const GAP: usize, Length>(PhantomData<(Kind, Length)>);

impl<Kind, const GAP: usize, Length> Frame<Kind, GAP, Length>
where
    Kind: for<'any> Layout<'any> + Bits + TryFrom<u64>,
    Length: for<'any> Layout<'any> + TryInto<usize> + TryFrom<usize>,
{
    const LENGTH_POSITION: usize = size_of::<Kind>().saturating_add(GAP);

    pub(crate) fn open<'data>(reader: &mut Reader<'data>) -> Result<(u64, Reader<'data>)> {
        let kind = reader.clone().read::<Kind>()?.pack()?;
        let content = open_span::<Length>(reader, Self::LENGTH_POSITION)?;
        Ok((kind, content))
    }

    pub(crate) fn close(writer: &mut Writer<'_>, start: usize, kind: u64) -> Result<()> {
        let kind = Kind::try_from(kind).map_err(|_| Error::ValueOutOfRange)?;
        patch(writer, start, &kind)?;
        close_span::<Length>(writer, start, Self::LENGTH_POSITION)
    }
}

pub(crate) fn open_span<'data, Length>(
    reader: &mut Reader<'data>,
    position: usize,
) -> Result<Reader<'data>>
where
    Length: Layout<'data> + TryInto<usize>,
{
    let mut header = reader.clone();
    header.skip(position)?;
    let length = size(header.read::<Length>()?);
    if length < header.position().saturating_sub(reader.position()) {
        return Err(reader.invalid_structure());
    }
    reader.split(length)
}

pub(crate) fn close_span<Length>(
    writer: &mut Writer<'_>,
    start: usize,
    position: usize,
) -> Result<()>
where
    Length: for<'any> Layout<'any> + TryFrom<usize>,
{
    let length: Length = measure(writer.position().saturating_sub(start))?;
    patch(writer, start.saturating_add(position), &length)
}
