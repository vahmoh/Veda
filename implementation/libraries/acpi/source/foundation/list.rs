// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// A sequence of structures, encoded in a table or decoded in memory, that reads the same.

use core::fmt::{self, Debug, Formatter};
use core::iter::{FusedIterator, from_fn};

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{Layout, Selected, length, size};
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;

pub struct List<'data, Element> {
    source: Source<'data, Element>,
}

enum Source<'data, Element> {
    Encoded {
        bytes: &'data [u8],
        position: usize,
        count: Option<usize>,
    },
    Scattered {
        table: &'data [u8],
        position: usize,
        count: usize,
    },
    Decoded(&'data [Element]),
}

impl<'data, Element> List<'data, Element> {
    #[must_use]
    pub const fn new(elements: &'data [Element]) -> Self {
        Self {
            source: Source::Decoded(elements),
        }
    }

    #[must_use]
    pub const fn from_reader(reader: &Reader<'data>) -> Self {
        Self::encoded(reader, None)
    }

    pub(crate) const fn counted(reader: &Reader<'data>, count: usize) -> Self {
        Self::encoded(reader, Some(count))
    }

    pub(crate) const fn scattered(reader: &Reader<'data>, count: usize) -> Self {
        Self {
            source: Source::Scattered {
                table: reader.remaining(),
                position: reader.position(),
                count,
            },
        }
    }

    const fn encoded(reader: &Reader<'data>, count: Option<usize>) -> Self {
        Self {
            source: Source::Encoded {
                bytes: reader.remaining(),
                position: reader.position(),
                count,
            },
        }
    }

    pub(crate) const fn position(&self) -> Option<usize> {
        match self.source {
            Source::Encoded {
                bytes: [_, ..],
                position,
                ..
            }
            | Source::Scattered { position, .. } => Some(position),
            _ => None,
        }
    }

    const fn is_exhausted(&self) -> bool {
        match self.source {
            Source::Encoded { bytes, count, .. } => match count {
                Some(count) => count == 0,
                None => bytes.is_empty(),
            },
            Source::Scattered { count, .. } => count == 0,
            Source::Decoded(elements) => elements.is_empty(),
        }
    }
}

impl<'data, Element: Layout<'data> + Copy> List<'data, Element> {
    #[must_use]
    pub const fn iter(&self) -> Elements<'data, Element> {
        Elements { remaining: *self }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }

    pub(crate) fn resolve(&self, reference: u32, start: usize) -> Result<Element> {
        let position = size(reference);
        match self.source {
            Source::Encoded {
                bytes,
                position: first,
                ..
            } => {
                let skipped = position.checked_sub(first);
                let bytes = skipped.and_then(|skipped| bytes.get(skipped..));
                let bytes = bytes.filter(|bytes| !bytes.is_empty());
                Reader::at(bytes.ok_or(Error::IndexOutOfBounds)?, position).read()
            }
            Source::Scattered { table, .. } => Reader::at(table, position).read(),
            Source::Decoded(elements) => {
                let mut places = self.references(start).zip(elements);
                let found = places.find(|(place, _)| *place == Ok(reference));
                let element = found.map(|(_, element)| *element);
                element.ok_or(Error::IndexOutOfBounds)
            }
        }
    }

    pub(crate) fn references(
        &self,
        start: usize,
    ) -> impl Iterator<Item = Result<u32>> + use<'data, Element> {
        let mut elements = self.iter();
        let mut position: Result<usize> = Ok(self.position().unwrap_or(start));
        from_fn(move || {
            let current = position;
            let element = elements.next()?;
            let next = elements.remaining.position();
            let measured = || Ok(current?.saturating_add(length(&element?)?));
            position = next.map_or_else(measured, Ok);
            Some(element.and_then(|_| Ok(current?.try_into()?)))
        })
    }
}

impl<Element> Clone for List<'_, Element> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Element> Copy for List<'_, Element> {}

impl<Element> Clone for Source<'_, Element> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Element> Copy for Source<'_, Element> {}

impl<Element> Default for List<'_, Element> {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl<'data, Element: Layout<'data> + Copy> Layout<'data> for List<'data, Element> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let list = Self::from_reader(reader);
        reader.rest();
        Ok(list)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self.source {
            Source::Encoded { bytes, .. } => writer.append(bytes),
            Source::Scattered { .. } => self.iter().try_for_each(|element| writer.write(&element?)),
            Source::Decoded(elements) => elements
                .iter()
                .try_for_each(|element| writer.write(element)),
        }
    }
}

impl<'data, Element: Layout<'data> + Copy> Selected<'data> for List<'data, Element> {
    fn selector(&self) -> Result<u64> {
        let count = match self.source {
            Source::Encoded {
                count: Some(count), ..
            }
            | Source::Scattered { count, .. } => count,
            Source::Encoded { .. } => self.iter().count(),
            Source::Decoded(elements) => elements.len(),
        };
        Ok(count.try_into()?)
    }

    fn decode_selected(reader: &mut Reader<'data>, selector: u64) -> Result<Self> {
        let mut ahead = reader.clone();
        for _ in 0..selector {
            let position = ahead.position();
            let outcome = ahead.read::<Element>();
            if ahead.position() == position {
                return Err(outcome.err().unwrap_or_else(|| ahead.invalid_structure()));
            }
        }
        let length = ahead.position().saturating_sub(reader.position());
        Ok(Self::counted(&reader.split(length)?, size(selector)))
    }

    fn encode_selected(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(self)
    }
}

impl<'data, Element: Layout<'data> + Copy + PartialEq> PartialEq for List<'data, Element> {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}

impl<'data, Element: Layout<'data> + Copy + Eq> Eq for List<'data, Element> {}

impl<'data, Element: Layout<'data> + Copy + Debug> Debug for List<'data, Element> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.debug_list().entries(self.iter()).finish()
    }
}

impl<'data, Element> From<&'data [Element]> for List<'data, Element> {
    fn from(elements: &'data [Element]) -> Self {
        Self::new(elements)
    }
}

impl<'data, Element: Layout<'data> + Copy> IntoIterator for List<'data, Element> {
    type IntoIter = Elements<'data, Element>;
    type Item = Result<Element>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'data, Element: Layout<'data> + Copy> IntoIterator for &List<'data, Element> {
    type IntoIter = Elements<'data, Element>;
    type Item = Result<Element>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

pub struct Elements<'data, Element> {
    remaining: List<'data, Element>,
}

impl<Element> Clone for Elements<'_, Element> {
    fn clone(&self) -> Self {
        Self {
            remaining: self.remaining,
        }
    }
}

impl<'data, Element: Layout<'data> + Copy + Debug> Debug for Elements<'data, Element> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        self.remaining.fmt(formatter)
    }
}

impl<'data, Element: Layout<'data> + Copy> Iterator for Elements<'data, Element> {
    type Item = Result<Element>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining.is_exhausted() {
            return None;
        }
        match self.remaining.source {
            Source::Encoded {
                bytes,
                position,
                count,
            } => {
                let mut reader = Reader::at(bytes, position);
                let element = reader.read();
                if reader.position() == position {
                    self.remaining = List::default();
                    let is_padding = count.is_none() && bytes.iter().all(|byte| *byte == 0);
                    let failure = element.and_then(|_| Err(reader.invalid_structure()));
                    return (!is_padding).then_some(failure);
                }
                let count = count.map(|count| count.saturating_sub(1));
                self.remaining = List::encoded(&reader, count);
                Some(element)
            }
            Source::Scattered {
                table,
                position,
                count,
            } => {
                let mut reader = Reader::at(table, position);
                let element = reader.read();
                let is_lost = reader.position() == position;
                let count = if is_lost { 0 } else { count.saturating_sub(1) };
                self.remaining = List::scattered(&reader, count);
                Some(element)
            }
            Source::Decoded(elements) => {
                let (first, rest) = elements.split_first()?;
                self.remaining = List::new(rest);
                Some(Ok(*first))
            }
        }
    }
}

impl<'data, Element: Layout<'data> + Copy> FusedIterator for Elements<'data, Element> {}
