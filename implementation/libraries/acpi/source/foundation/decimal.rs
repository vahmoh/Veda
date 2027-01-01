// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Binary coded decimal numbers, which spend four bits on every digit.

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;

const DIGITS: u32 = 16;
const BITS_PER_DIGIT: u32 = 4;
const LARGEST_DIGIT: u8 = 9;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CodedDecimal(u8);

impl CodedDecimal {
    pub const fn new(value: u8) -> Result<Self> {
        let (tens, ones) = (value / 10, value % 10);
        if tens > LARGEST_DIGIT {
            return Err(Error::ValueOutOfRange);
        }
        Ok(Self(tens.wrapping_shl(BITS_PER_DIGIT) | ones))
    }

    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    #[must_use]
    pub const fn to_bits(self) -> u8 {
        self.0
    }

    pub const fn value(self) -> Result<u8> {
        let (tens, ones) = (self.0.wrapping_shr(BITS_PER_DIGIT), self.0 & 0x0F);
        if tens > LARGEST_DIGIT || ones > LARGEST_DIGIT {
            return Err(Error::ValueOutOfRange);
        }
        Ok(tens.wrapping_mul(10).wrapping_add(ones))
    }
}

impl Layout<'_> for CodedDecimal {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        reader.read().map(Self)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&self.0)
    }
}

pub(crate) fn from_coded_decimal(coded: u64) -> Result<u64> {
    let mut value = 0_u64;
    for position in (0..DIGITS).rev() {
        let digit = coded.wrapping_shr(position.wrapping_mul(BITS_PER_DIGIT)) & 0x0F;
        if digit > LARGEST_DIGIT.into() {
            return Err(Error::ValueOutOfRange);
        }
        value = value.wrapping_mul(10).wrapping_add(digit);
    }
    Ok(value)
}

pub(crate) fn to_coded_decimal(value: u64) -> Result<u64> {
    let mut remaining = value;
    let mut coded = 0_u64;
    for position in 0..DIGITS {
        coded |= (remaining % 10).wrapping_shl(position.wrapping_mul(BITS_PER_DIGIT));
        remaining /= 10;
    }
    if remaining == 0 {
        Ok(coded)
    } else {
        Err(Error::ValueOutOfRange)
    }
}
