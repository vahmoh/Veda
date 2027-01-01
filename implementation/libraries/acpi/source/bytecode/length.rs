// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The variable width package length that encloses blocks and measures field units.

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::reader::Reader;
use crate::foundation::slice::padded;
use crate::foundation::writer::Writer;

const SINGLE_BYTE_MAXIMUM: u32 = 0x3F;
const MAXIMUM: u32 = 0x0FFF_FFFF;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackageLength(u32);

impl PackageLength {
    pub const fn new(value: u32) -> Result<Self> {
        if value > MAXIMUM {
            Err(Error::ValueOutOfRange)
        } else {
            Ok(Self(value))
        }
    }

    pub fn enclosing(content: usize) -> Result<Self> {
        let content = u32::try_from(content)?;
        (1..=4)
            .find_map(|width| {
                Self::new(content.saturating_add(width))
                    .ok()
                    .filter(|length| length.width() == width)
            })
            .ok_or(Error::ValueOutOfRange)
    }

    pub fn open<'code>(reader: &mut Reader<'code>) -> Result<Reader<'code>> {
        let mut enclosed = reader.clone();
        let length = enclosed.read::<Self>()?.0;
        let width = enclosed.position().saturating_sub(reader.position());
        let length = usize::try_from(length).map_err(|_| reader.unexpected_end())?;
        let mut content = reader.split(length)?;
        content
            .skip(width)
            .map_err(|_| content.invalid_structure())?;
        Ok(content)
    }

    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }

    const fn width(self) -> u32 {
        match self.0 {
            0..=SINGLE_BYTE_MAXIMUM => 1,
            0x40..=0x0FFF => 2,
            0x1000..=0x000F_FFFF => 3,
            _ => 4,
        }
    }
}

impl Layout<'_> for PackageLength {
    #[inline]
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let mut ahead = reader.clone();
        let lead: u8 = ahead.read()?;
        let following = lead.wrapping_shr(6);
        if following != 0 && lead & 0x30 != 0 {
            return Err(reader.invalid_structure());
        }
        let bytes = padded(ahead.take(following.into())?);
        *reader = ahead;
        if following == 0 {
            return Ok(Self(lead.into()));
        }
        Ok(Self(
            u32::from_le_bytes(bytes).wrapping_shl(4) | u32::from(lead & 0x0F),
        ))
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        if self.0 <= SINGLE_BYTE_MAXIMUM {
            return writer.append(self.0.to_le_bytes().get(..1).unwrap_or_default());
        }
        let following = self.width().saturating_sub(1);
        let lead = following.wrapping_shl(6) | (self.0 & 0x0F);
        writer.append(lead.to_le_bytes().get(..1).unwrap_or_default())?;
        let length = usize::try_from(following).unwrap_or_default();
        writer.append(
            self.0
                .wrapping_shr(4)
                .to_le_bytes()
                .get(..length)
                .unwrap_or_default(),
        )
    }
}
