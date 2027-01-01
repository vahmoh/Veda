// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Text as firmware stores it: byte strings that should be printable but are never trusted.

use core::fmt::{self, Debug, Display, Formatter, Write};

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{Layout, Selected, size};
use crate::foundation::reader::Reader;
use crate::foundation::slice;
use crate::foundation::writer::Writer;

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Text<'data>(&'data [u8]);

impl<'data> Text<'data> {
    #[must_use]
    pub const fn new(bytes: &'data [u8]) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub const fn bytes(self) -> &'data [u8] {
        self.0
    }

    #[must_use]
    pub const fn length(self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub const fn as_str(self) -> Option<&'data str> {
        if let Ok(text) = core::str::from_utf8(self.0) {
            Some(text)
        } else {
            None
        }
    }

    #[must_use]
    pub fn until_terminator(self) -> Self {
        let length = self
            .0
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(self.0.len());
        Self(self.0.get(..length).unwrap_or_default())
    }
}

impl<'data> Layout<'data> for Text<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let text = Self(reader.remaining()).until_terminator();
        let terminated = text.length().saturating_add(1);
        reader.skip(terminated.min(reader.remaining().len()))?;
        Ok(text)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        if self.0.contains(&0) {
            return Err(Error::ValueOutOfRange);
        }
        writer.append(self.0)?;
        writer.write(&0_u8)
    }
}

impl<'data> Selected<'data> for Text<'data> {
    fn selector(&self) -> Result<u64> {
        Ok(self.length().saturating_add(1).try_into()?)
    }

    fn decode_selected(reader: &mut Reader<'data>, selector: u64) -> Result<Self> {
        reader.split(size(selector))?.read()
    }

    fn encode_selected(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(self)
    }
}

impl<'data> From<&'data str> for Text<'data> {
    fn from(text: &'data str) -> Self {
        Self(text.as_bytes())
    }
}

impl PartialEq<str> for Text<'_> {
    fn eq(&self, other: &str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl PartialEq<&str> for Text<'_> {
    fn eq(&self, other: &&str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl Display for Text<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| match *byte {
            b' '..=b'~' => formatter.write_char((*byte).into()),
            _ => write!(formatter, "\\x{byte:02X}"),
        })
    }
}

impl Debug for Text<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "\"{self}\"")
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WideText<'data>(&'data [u8]);

impl<'data> WideText<'data> {
    #[must_use]
    pub const fn new(bytes: &'data [u8]) -> Self {
        Self(bytes)
    }

    pub fn encode(text: &str, memory: &'data mut [u8]) -> Result<Self> {
        let mut writer = Writer::new(memory);
        for unit in text.encode_utf16() {
            writer.write(&unit)?;
        }
        writer.write(&0_u16)?;
        Ok(Self(writer.finish()))
    }

    #[must_use]
    pub const fn bytes(self) -> &'data [u8] {
        self.0
    }

    pub fn units(self) -> impl Iterator<Item = u16> + Clone + 'data {
        let (pairs, _) = self.0.as_chunks();
        pairs.iter().map(|pair| u16::from_le_bytes(*pair))
    }

    pub fn characters(self) -> impl Iterator<Item = char> + Clone + 'data {
        char::decode_utf16(self.units().take_while(|unit| *unit != 0))
            .map(|character| character.unwrap_or(char::REPLACEMENT_CHARACTER))
    }
}

impl<'data> Layout<'data> for WideText<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        Ok(Self(reader.rest()))
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.append(self.0)
    }
}

impl<'data> Selected<'data> for WideText<'data> {
    fn selector(&self) -> Result<u64> {
        Ok(self.0.len().try_into()?)
    }

    fn decode_selected(reader: &mut Reader<'data>, selector: u64) -> Result<Self> {
        reader.take(size(selector)).map(Self)
    }

    fn encode_selected(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.append(self.0)
    }
}

impl PartialEq<str> for WideText<'_> {
    fn eq(&self, other: &str) -> bool {
        self.characters().eq(other.chars())
    }
}

impl PartialEq<&str> for WideText<'_> {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

impl Display for WideText<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        self.characters().try_for_each(|character| {
            if character.is_control() {
                write!(formatter, "{}", character.escape_unicode())
            } else {
                formatter.write_char(character)
            }
        })
    }
}

impl Debug for WideText<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "\"{self}\"")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FixedText<const LENGTH: usize>([u8; LENGTH]);

impl<const LENGTH: usize> FixedText<LENGTH> {
    #[must_use]
    pub const fn new(bytes: [u8; LENGTH]) -> Self {
        Self(bytes)
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut bytes = [b' '; LENGTH];
        if text.len() > LENGTH || !text.bytes().all(|byte| matches!(byte, b' '..=b'~')) {
            return Err(Error::InvalidText);
        }
        slice::copy(text.as_bytes(), &mut bytes);
        Ok(Self(bytes))
    }

    #[must_use]
    pub const fn bytes(self) -> [u8; LENGTH] {
        self.0
    }

    #[must_use]
    pub fn trimmed(&self) -> Text<'_> {
        let padding = self
            .0
            .iter()
            .rev()
            .take_while(|byte| matches!(**byte, b' ' | 0))
            .count();
        Text::new(
            self.0
                .get(..LENGTH.saturating_sub(padding))
                .unwrap_or_default(),
        )
    }
}

impl<const LENGTH: usize> Default for FixedText<LENGTH> {
    fn default() -> Self {
        Self([b' '; LENGTH])
    }
}

impl<const LENGTH: usize> Display for FixedText<LENGTH> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(&self.trimmed(), formatter)
    }
}

impl<const LENGTH: usize> Debug for FixedText<LENGTH> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Debug::fmt(&self.trimmed(), formatter)
    }
}

impl<const LENGTH: usize> Layout<'_> for FixedText<LENGTH> {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        reader.array().map(Self)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.append(&self.0)
    }
}
