// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Namespace names: four character segments and the paths built from them, in every spelling.

use core::fmt::{self, Debug, Display, Formatter};
use core::hash::{Hash, Hasher};

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::numeral::digit;
use crate::foundation::reader::Reader;
use crate::foundation::text::Text;
use crate::foundation::writer::Writer;

const ROOT: u8 = b'\\';
const PARENT: u8 = b'^';
const EMPTY: u8 = 0x00;
const DUAL: u8 = 0x2E;
const MULTIPLE: u8 = 0x2F;

pub(crate) const LONGEST_PATH: u8 = u8::MAX;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Segment([u8; 4]);

impl Segment {
    pub(crate) const fn literal(bytes: [u8; 4]) -> Self {
        Self(bytes)
    }

    pub const fn from_bytes(bytes: [u8; 4]) -> Result<Self> {
        let [first, second, third, fourth] = bytes;
        if is_leading(first) && is_following(second) && is_following(third) && is_following(fourth)
        {
            Ok(Self(bytes))
        } else {
            Err(Error::InvalidText)
        }
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut bytes = [b'_'; 4];
        if text.is_empty() || text.len() > bytes.len() {
            return Err(Error::InvalidText);
        }
        for (target, source) in bytes.iter_mut().zip(text.bytes()) {
            *target = source.to_ascii_uppercase();
        }
        Self::from_bytes(bytes)
    }

    const fn repaired(bytes: [u8; 4]) -> Self {
        let [first, second, third, fourth] = bytes;
        let first = if is_leading(first) { first } else { b'_' };
        Self([first, repair(second), repair(third), repair(fourth)])
    }

    #[must_use]
    pub const fn numbered(prefix: u8, number: u8) -> Self {
        Self([
            b'_',
            prefix,
            digit(number.wrapping_shr(4)),
            digit(number & 0xF),
        ])
    }

    #[must_use]
    pub const fn bytes(self) -> [u8; 4] {
        self.0
    }
}

const fn is_leading(byte: u8) -> bool {
    byte.is_ascii_uppercase() || byte == b'_'
}

const fn is_following(byte: u8) -> bool {
    is_leading(byte) || byte.is_ascii_digit()
}

const fn repair(byte: u8) -> u8 {
    let byte = byte.to_ascii_uppercase();
    if is_following(byte) { byte } else { b'_' }
}

impl Display for Segment {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let [first, following @ ..] = &self.0;
        let padding = following
            .iter()
            .rev()
            .take_while(|byte| **byte == b'_')
            .count();
        let visible = following
            .get(..following.len().saturating_sub(padding))
            .unwrap_or_default();
        write!(formatter, "{}{}", char::from(*first), Text::new(visible))
    }
}

impl Debug for Segment {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(self, formatter)
    }
}

impl Layout<'_> for Segment {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let mut ahead = reader.clone();
        let bytes: [u8; 4] = ahead.array()?;
        if !is_leading(bytes[0]) {
            return Err(reader.invalid_structure());
        }
        *reader = ahead;
        Ok(Self::repaired(bytes))
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.append(&self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    Root,
    Scope { ascent: usize },
}

#[derive(Clone, Copy)]
pub struct Path<'name> {
    origin: Origin,
    spelling: Spelling<'name>,
}

#[derive(Clone, Copy, Debug)]
enum Spelling<'name> {
    Source(&'name str),
    Machine(&'name [[u8; 4]]),
}

impl<'name> Path<'name> {
    pub const ROOT: Self = Self {
        origin: Origin::Root,
        spelling: Spelling::Machine(&[]),
    };

    pub fn parse(text: &'name str) -> Result<Self> {
        let relative = text.trim_start_matches(char::from(PARENT));
        let names = relative.trim_start_matches(char::from(ROOT));
        let origin = match text.len().saturating_sub(relative.len()) {
            ascent if names.len() == relative.len() => Origin::Scope { ascent },
            0 => Origin::Root,
            _ => return Err(Error::InvalidText),
        };
        if !names.is_empty() {
            names
                .split('.')
                .try_for_each(|name| Segment::parse(name).map(drop))?;
        }
        Ok(Self {
            origin,
            spelling: Spelling::Source(names),
        })
    }

    pub(crate) const fn relative(segments: &'name [[u8; 4]]) -> Self {
        Self {
            origin: Origin::Scope { ascent: 0 },
            spelling: Spelling::Machine(segments),
        }
    }

    #[must_use]
    pub const fn origin(&self) -> Origin {
        self.origin
    }

    #[must_use]
    pub const fn segments(&self) -> Segments<'name> {
        Segments {
            spelling: self.spelling,
        }
    }

    #[must_use]
    pub fn is_simple(&self) -> bool {
        self.lone_segment().is_some()
    }

    pub(crate) fn lone_segment(&self) -> Option<Segment> {
        let mut segments = self.segments();
        let first = segments.next();
        let is_lone = self.origin == Origin::Scope { ascent: 0 } && segments.is_empty();
        first.filter(|_| is_lone)
    }

    pub(crate) const fn starts_with(byte: u8) -> bool {
        is_leading(byte) || matches!(byte, ROOT | PARENT | DUAL | MULTIPLE)
    }
}

impl<'name> TryFrom<&'name str> for Path<'name> {
    type Error = Error;

    fn try_from(text: &'name str) -> Result<Self> {
        Self::parse(text)
    }
}

impl<'name> From<&'name Segment> for Path<'name> {
    fn from(segment: &'name Segment) -> Self {
        Self {
            origin: Origin::Scope { ascent: 0 },
            spelling: Spelling::Machine(core::slice::from_ref(&segment.0)),
        }
    }
}

impl PartialEq for Path<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.origin == other.origin && self.segments().eq(other.segments())
    }
}

impl Eq for Path<'_> {}

impl Hash for Path<'_> {
    fn hash<State: Hasher>(&self, state: &mut State) {
        self.origin.hash(state);
        self.segments().for_each(|segment| segment.hash(state));
    }
}

impl Display for Path<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self.origin {
            Origin::Root => formatter.write_str("\\")?,
            Origin::Scope { ascent } => (0..ascent).try_for_each(|_| formatter.write_str("^"))?,
        }
        let mut segments = self.segments();
        segments
            .next()
            .map_or(Ok(()), |first| Display::fmt(&first, formatter))?;
        segments.try_for_each(|segment| write!(formatter, ".{segment}"))
    }
}

impl Debug for Path<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(self, formatter)
    }
}

impl<'name> Layout<'name> for Path<'name> {
    fn decode(reader: &mut Reader<'name>) -> Result<Self> {
        let mut start = reader.clone();
        let mut origin = Origin::Scope { ascent: 0 };
        loop {
            let mut ahead = start.clone();
            origin = match (ahead.read()?, origin) {
                (ROOT, Origin::Scope { ascent: 0 }) => Origin::Root,
                (PARENT, Origin::Scope { ascent }) => Origin::Scope {
                    ascent: ascent.saturating_add(1),
                },
                _ => break,
            };
            start = ahead;
        }
        let mut ahead = start.clone();
        let count = match ahead.read()? {
            EMPTY => 0,
            DUAL => 2,
            MULTIPLE => match ahead.read()? {
                0_u8 => return Err(start.invalid_structure()),
                count => usize::from(count),
            },
            _ => {
                ahead = start.clone();
                1
            }
        };
        let (segments, _) = ahead.take(count.saturating_mul(4))?.as_chunks::<4>();
        if segments
            .first()
            .is_some_and(|[first, ..]| !is_leading(*first))
        {
            return Err(start.invalid_structure());
        }
        *reader = ahead;
        Ok(Self {
            origin,
            spelling: Spelling::Machine(segments),
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self.origin {
            Origin::Root => writer.write(&ROOT)?,
            Origin::Scope { ascent } => writer.fill(PARENT, ascent)?,
        }
        match self.segments().count() {
            0 => writer.write(&EMPTY)?,
            1 => (),
            2 => writer.write(&DUAL)?,
            count => {
                writer.write(&MULTIPLE)?;
                writer.write(&u8::try_from(count)?)?;
            }
        }
        self.segments()
            .try_for_each(|segment| writer.write(&segment))
    }
}

#[derive(Clone, Debug)]
pub struct Segments<'name> {
    spelling: Spelling<'name>,
}

impl<'name> Segments<'name> {
    const fn is_empty(&self) -> bool {
        match self.spelling {
            Spelling::Source(text) => text.is_empty(),
            Spelling::Machine(segments) => segments.is_empty(),
        }
    }

    fn next_spelled(&mut self, text: &'name str) -> Option<Segment> {
        let (first, rest) = text.split_once('.').unwrap_or((text, ""));
        self.spelling = Spelling::Source(rest);
        Segment::parse(first).ok()
    }
}

impl Iterator for Segments<'_> {
    type Item = Segment;

    #[inline]
    fn next(&mut self) -> Option<Segment> {
        match self.spelling {
            Spelling::Source(text) => self.next_spelled(text),
            Spelling::Machine(segments) => {
                let (first, rest) = segments.split_first()?;
                self.spelling = Spelling::Machine(rest);
                Some(Segment::from_bytes(*first).unwrap_or_else(|_| Segment::repaired(*first)))
            }
        }
    }
}
