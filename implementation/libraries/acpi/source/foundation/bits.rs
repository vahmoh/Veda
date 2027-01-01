// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Describes packed flags and named values declaratively, whatever width they fill.

use crate::foundation::error::{Error, Result};

pub(crate) trait Bits: Copy {
    fn unpack(bits: u64) -> Self;

    fn pack(self) -> Result<u64>;
}

impl Bits for bool {
    fn unpack(bits: u64) -> Self {
        bits != 0
    }

    fn pack(self) -> Result<u64> {
        Ok(self.into())
    }
}

macro_rules! integers {
    ($($integer:ty)*) => {
        $(
            impl Bits for $integer {
                fn unpack(bits: u64) -> Self {
                    Self::try_from(bits).unwrap_or(Self::MAX)
                }

                fn pack(self) -> Result<u64> {
                    Ok(self.into())
                }
            }
        )*
    };
}

integers!(u8 u16 u32 u64);

pub(crate) fn extract<Value: Bits>(bits: u64, low: u32, high: u32) -> Value {
    let width = high.saturating_sub(low).saturating_add(1);
    let mask = u64::MAX
        .checked_shr(u64::BITS.saturating_sub(width))
        .unwrap_or_default();
    Value::unpack(bits.checked_shr(low).unwrap_or_default() & mask)
}

pub(crate) fn insert<Value: Bits>(value: Value, low: u32, high: u32) -> Result<u64> {
    let width = high.saturating_sub(low).saturating_add(1);
    let bits = value.pack()?;
    if bits.checked_shr(width).unwrap_or_default() != 0 {
        return Err(Error::ValueOutOfRange);
    }
    Ok(bits.checked_shl(low).unwrap_or_default())
}

macro_rules! bits {
    (@high $low:literal) => { $low };
    (@high $low:literal $high:literal) => { $high };
    ($visibility:vis struct $name:ident: $storage:ty {
        $($field:ident: $kind:ty = $low:literal $(..= $high:literal)?,)*
    }) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        $visibility struct $name {
            $(pub $field: $kind,)*
        }

        impl $name {
            #[must_use]
            $visibility fn from_bits(bits: $storage) -> Self {
                use $crate::foundation::bits::{bits, extract};
                let bits = bits.into();
                Self { $($field: extract(bits, $low, bits!(@high $low $($high)?)),)* }
            }

            $visibility fn to_bits(self) -> $crate::foundation::error::Result<$storage> {
                use $crate::foundation::bits::{Bits, bits, insert};
                let mut packed = 0;
                $(packed |= insert(self.$field, $low, bits!(@high $low $($high)?))?;)*
                Ok(Bits::unpack(packed))
            }
        }

        impl $crate::foundation::bits::Bits for $name {
            fn unpack(bits: u64) -> Self {
                Self::from_bits($crate::foundation::bits::Bits::unpack(bits))
            }

            fn pack(self) -> $crate::foundation::error::Result<u64> {
                self.to_bits().map(Into::into)
            }
        }

        impl $crate::foundation::layout::Layout<'_> for $name {
            fn decode(
                reader: &mut $crate::foundation::reader::Reader<'_>,
            ) -> $crate::foundation::error::Result<Self> {
                reader.read().map(Self::from_bits)
            }

            fn encode(
                &self,
                writer: &mut $crate::foundation::writer::Writer<'_>,
            ) -> $crate::foundation::error::Result<()> {
                writer.write(&self.to_bits()?)
            }
        }
    };
}
pub(crate) use bits;

macro_rules! choice {
    ($visibility:vis enum $name:ident { $first:ident, $second:ident, }) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        $visibility enum $name {
            #[default]
            $first,
            $second,
        }

        impl $crate::foundation::bits::Bits for $name {
            fn unpack(bits: u64) -> Self {
                if bits == 0 { Self::$first } else { Self::$second }
            }

            fn pack(self) -> $crate::foundation::error::Result<u64> {
                Ok((self == Self::$second).into())
            }
        }
    };
}
pub(crate) use choice;

macro_rules! enumeration {
    ($visibility:vis enum $name:ident: $storage:ty { $($variant:ident = $value:literal,)* }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        $visibility enum $name {
            $($variant,)*
            Unknown($storage),
        }

        impl From<$storage> for $name {
            fn from(value: $storage) -> Self {
                match value {
                    $($value => Self::$variant,)*
                    _ => Self::Unknown(value),
                }
            }
        }

        impl From<$name> for $storage {
            fn from(value: $name) -> Self {
                match value {
                    $($name::$variant => $value,)*
                    $name::Unknown(value) => value,
                }
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::from(0)
            }
        }

        impl $crate::foundation::bits::Bits for $name {
            fn unpack(bits: u64) -> Self {
                Self::from(<$storage as $crate::foundation::bits::Bits>::unpack(bits))
            }

            fn pack(self) -> $crate::foundation::error::Result<u64> {
                Ok(<$storage>::from(self).into())
            }
        }

        impl $crate::foundation::layout::Layout<'_> for $name {
            fn decode(
                reader: &mut $crate::foundation::reader::Reader<'_>,
            ) -> $crate::foundation::error::Result<Self> {
                reader.read().map(<Self as From<$storage>>::from)
            }

            fn encode(
                &self,
                writer: &mut $crate::foundation::writer::Writer<'_>,
            ) -> $crate::foundation::error::Result<()> {
                writer.write(&<$storage>::from(*self))
            }
        }
    };
}
pub(crate) use enumeration;
