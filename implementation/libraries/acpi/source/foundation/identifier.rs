// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Compact identifiers: universally unique ones and compressed plug and play ones.

use core::fmt::{self, Debug, Display, Formatter};

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::numeral;
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;

const GROUPS: [&[usize]; 5] = [
    &[3, 2, 1, 0],
    &[5, 4],
    &[7, 6],
    &[8, 9],
    &[10, 11, 12, 13, 14, 15],
];

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UniversallyUniqueIdentifier([u8; 16]);

impl UniversallyUniqueIdentifier {
    #[must_use]
    pub const fn new(digits: u128) -> Self {
        let mut bytes = digits.to_be_bytes();
        bytes.swap(0, 3);
        bytes.swap(1, 2);
        bytes.swap(4, 5);
        bytes.swap(6, 7);
        Self(bytes)
    }

    #[must_use]
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut bytes = [0; 16];
        let mut fields = text.split('-');
        for positions in GROUPS {
            let field = fields.next().ok_or(Error::InvalidText)?;
            let (digits, excess) = field.as_bytes().as_chunks::<2>();
            if !excess.is_empty() || digits.len() != positions.len() {
                return Err(Error::InvalidText);
            }
            for (position, pair) in positions.iter().zip(digits) {
                let byte = numeral::whole(pair, 16).and_then(|byte| byte.try_into().ok());
                if let Some(place) = bytes.get_mut(*position) {
                    *place = byte.ok_or(Error::InvalidText)?;
                }
            }
        }
        if fields.next().is_some() {
            Err(Error::InvalidText)
        } else {
            Ok(Self(bytes))
        }
    }

    #[must_use]
    pub const fn bytes(self) -> [u8; 16] {
        self.0
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Display for UniversallyUniqueIdentifier {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        for (index, positions) in GROUPS.iter().enumerate() {
            if index != 0 {
                formatter.write_str("-")?;
            }
            for byte in positions
                .iter()
                .filter_map(|position| self.0.get(*position))
            {
                write!(formatter, "{byte:02x}")?;
            }
        }
        Ok(())
    }
}

impl Debug for UniversallyUniqueIdentifier {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(self, formatter)
    }
}

impl Layout<'_> for UniversallyUniqueIdentifier {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        reader.array().map(Self)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.append(&self.0)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CompressedIdentifier(u32);

impl CompressedIdentifier {
    #[must_use]
    pub const fn from_value(value: u32) -> Self {
        Self(value)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let [first, second, third, product @ ..] = text.as_bytes() else {
            return Err(Error::InvalidText);
        };
        let mut value = 0_u16;
        for letter in [first, second, third] {
            if !letter.is_ascii_uppercase() {
                return Err(Error::InvalidText);
            }
            value = value.wrapping_shl(5) | u16::from(letter & 0x1F);
        }
        let product = numeral::whole(product, 16).filter(|_| product.len() == 4);
        let product = product.and_then(|product| u16::try_from(product).ok());
        let [low, high] = product.ok_or(Error::InvalidText)?.to_be_bytes();
        let [first, second] = value.to_be_bytes();
        Ok(Self(u32::from_le_bytes([first, second, low, high])))
    }

    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }

    #[must_use]
    pub fn characters(self) -> [u8; 7] {
        let value = self.0.swap_bytes();
        let letter = |shift: u32| 0x40 | (value.wrapping_shr(shift) & 0x1F).to_le_bytes()[0];
        let digit = |shift: u32| {
            let [nibble, ..] = (value.wrapping_shr(shift) & 0x0F).to_le_bytes();
            numeral::digit(nibble)
        };
        [
            letter(26),
            letter(21),
            letter(16),
            digit(12),
            digit(8),
            digit(4),
            digit(0),
        ]
    }
}

impl Display for CompressedIdentifier {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        self.characters()
            .iter()
            .try_for_each(|character| write!(formatter, "{}", char::from(*character)))
    }
}

impl Debug for CompressedIdentifier {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(self, formatter)
    }
}

impl Layout<'_> for CompressedIdentifier {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        reader.read().map(Self)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&self.0)
    }
}
