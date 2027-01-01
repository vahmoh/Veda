// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Texts as the source spells them: escape sequences are resolved and introduced.

use core::fmt::{self, Display, Formatter, Write};
use core::iter::from_fn;

use crate::foundation::error::{Error, Result};
use crate::foundation::numeral;

const ESCAPES: [(u8, u8); 10] = [
    (b'a', 0x07),
    (b'b', 0x08),
    (b't', 0x09),
    (b'n', 0x0A),
    (b'v', 0x0B),
    (b'f', 0x0C),
    (b'r', 0x0D),
    (b'"', b'"'),
    (b'\'', b'\''),
    (b'\\', b'\\'),
];

#[derive(Clone, Debug, Default)]
pub(crate) struct Characters<'text> {
    remaining: &'text [u8],
    is_spelled: bool,
}

impl<'text> Characters<'text> {
    pub(crate) const fn plain(text: &'text [u8]) -> Self {
        Self {
            remaining: text,
            is_spelled: false,
        }
    }

    pub(crate) const fn spelled(spelling: &'text [u8]) -> Self {
        Self {
            remaining: spelling,
            is_spelled: true,
        }
    }

    pub(crate) fn is_valid(&self) -> bool {
        let mut characters = self.clone();
        from_fn(|| characters.resolve()).all(|character| character.is_ok())
    }

    fn resolve(&mut self) -> Option<Result<u8>> {
        let (first, rest) = self.remaining.split_first()?;
        self.remaining = rest;
        let character = match (*first, rest.split_first()) {
            (first, _) if !self.is_spelled => Some(first),
            (b'\\', Some((b'0'..=b'7', _))) => self.number(8, 3),
            (b'\\', Some((b'x' | b'X', digits))) => {
                self.remaining = digits;
                self.number(16, 2)
            }
            (b'\\', Some((letter, rest))) => {
                self.remaining = rest;
                let escape = ESCAPES.iter().find(|(name, _)| name == letter);
                escape.map(|(_, value)| *value)
            }
            (first, _) => Some(first).filter(|first| matches!(first, 0x01..=0x7F)),
        };
        Some(character.ok_or(Error::InvalidText))
    }

    fn number(&mut self, radix: u32, maximum: usize) -> Option<u8> {
        let digits = self.remaining.get(..maximum).unwrap_or(self.remaining);
        let (length, number) = numeral::leading(digits, radix);
        self.remaining = self.remaining.get(length..).unwrap_or_default();
        let number = number.and_then(|number| u8::try_from(number).ok());
        number.filter(|number| *number != 0)
    }
}

impl Iterator for Characters<'_> {
    type Item = u8;

    fn next(&mut self) -> Option<u8> {
        self.resolve()?.ok()
    }
}

pub(crate) fn quote(characters: impl Iterator<Item = u8>, output: &mut impl Write) -> fmt::Result {
    output.write_char('"')?;
    for byte in characters {
        let escape = ESCAPES.iter().find(|(_, value)| *value == byte);
        match (escape, byte) {
            (Some((name, _)), _) if byte != b'\'' => {
                write!(output, "\\{}", char::from(*name))?;
            }
            (_, b' '..=b'~') => output.write_char(byte.into())?,
            _ => write!(output, "\\x{byte:02X}")?,
        }
    }
    output.write_char('"')
}

impl Display for Characters<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        quote(self.clone(), formatter)
    }
}
