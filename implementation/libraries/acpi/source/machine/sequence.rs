// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Sequences: the repeated elements of a package, one object each or several objects in a row.

use core::fmt::{self, Debug, Formatter};
use core::iter::FusedIterator;

use crate::bytecode::assembly::Term;
use crate::bytecode::field::enclose;
use crate::bytecode::operation::Argument;
use crate::foundation::error::{Error, Result};
use crate::foundation::writer::Writer;
use crate::machine::object::Object;
use crate::machine::shape::{self, Elements, Remainder, Row, Shape, open_package};

enum Source<'data, Element> {
    Supplied(&'data [Element]),
    Delivered(Elements<'data>),
}

impl<Element> Clone for Source<'_, Element> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Element> Copy for Source<'_, Element> {}

macro_rules! sequences {
    ($($name:ident $iterator:ident of $shape:ident;)*) => {
        $(
            pub struct $name<'data, Element> {
                source: Source<'data, Element>,
            }

            impl<'data, Element> $name<'data, Element> {
                #[must_use]
                pub const fn new(elements: &'data [Element]) -> Self {
                    Self {
                        source: Source::Supplied(elements),
                    }
                }
            }

            impl<'data, Element: $shape<'data> + Copy> $name<'data, Element> {
                #[must_use]
                pub const fn is_empty(&self) -> bool {
                    self.length() == 0
                }

                #[must_use]
                pub const fn iter(&self) -> $iterator<'data, Element> {
                    $iterator {
                        sequence: *self,
                        position: 0,
                    }
                }
            }

            impl<Element> Clone for $name<'_, Element> {
                fn clone(&self) -> Self {
                    *self
                }
            }

            impl<Element> Copy for $name<'_, Element> {}

            impl<Element> Default for $name<'_, Element> {
                fn default() -> Self {
                    Self::new(&[])
                }
            }

            impl<'data, Element> From<&'data [Element]> for $name<'data, Element> {
                fn from(elements: &'data [Element]) -> Self {
                    Self::new(elements)
                }
            }

            impl<'data, Element: $shape<'data> + Copy + PartialEq> PartialEq
                for $name<'data, Element>
            {
                fn eq(&self, other: &Self) -> bool {
                    self.iter().eq(other.iter())
                }
            }

            impl<'data, Element: $shape<'data> + Copy + Eq> Eq for $name<'data, Element> {}

            impl<'data, Element: $shape<'data> + Copy + Debug> Debug for $name<'data, Element> {
                fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
                    formatter.debug_list().entries(self.iter()).finish()
                }
            }

            impl<'data, Element: $shape<'data> + Copy> IntoIterator for $name<'data, Element> {
                type IntoIter = $iterator<'data, Element>;
                type Item = Result<Element>;

                fn into_iter(self) -> Self::IntoIter {
                    self.iter()
                }
            }

            impl<'data, Element: $shape<'data> + Copy> IntoIterator for &$name<'data, Element> {
                type IntoIter = $iterator<'data, Element>;
                type Item = Result<Element>;

                fn into_iter(self) -> Self::IntoIter {
                    self.iter()
                }
            }

            impl<'data, Element: $shape<'data> + Copy> Remainder<'data> for $name<'data, Element> {
                fn remaining(elements: Elements<'data>) -> Self {
                    Self {
                        source: Source::Delivered(elements.without_vacancies()),
                    }
                }

                fn limited(elements: Elements<'data>, count: usize) -> Self {
                    let limit = count.saturating_mul(Self::STRIDE);
                    Self::remaining(elements.limited_to(limit))
                }

                fn count(&self) -> usize {
                    self.length()
                }

                fn width(&self) -> usize {
                    self.length().saturating_mul(Self::STRIDE)
                }

                fn spread_all(&self, writer: &mut Writer<'_>) -> Result<()> {
                    self.iter().try_for_each(|element| Self::write(&element?, writer))
                }
            }

            impl<'data, Element: $shape<'data> + Copy> Shape<'data> for $name<'data, Element> {
                const IS_PACKAGE: bool = true;

                fn from_object(object: Object<'data>) -> Result<Self> {
                    Self::open(object)
                }

                fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
                    let start = open_package(self.width(), writer)?;
                    self.spread_all(writer)?;
                    enclose(start, writer)
                }
            }

            impl<'data, Element: $shape<'data> + Copy> Term for $name<'data, Element> {
                fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
                    shape::assemble(self, place, writer)
                }
            }

            pub struct $iterator<'data, Element> {
                sequence: $name<'data, Element>,
                position: usize,
            }

            impl<Element> Clone for $iterator<'_, Element> {
                fn clone(&self) -> Self {
                    Self {
                        sequence: self.sequence,
                        position: self.position,
                    }
                }
            }

            impl<'data, Element: $shape<'data> + Copy + Debug> Debug for $iterator<'data, Element> {
                fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
                    formatter.debug_list().entries(self.clone()).finish()
                }
            }

            impl<'data, Element: $shape<'data> + Copy> Iterator for $iterator<'data, Element> {
                type Item = Result<Element>;

                fn next(&mut self) -> Option<Self::Item> {
                    let element = self.sequence.get(self.position)?;
                    self.position = self.position.saturating_add(1);
                    Some(element)
                }

                fn size_hint(&self) -> (usize, Option<usize>) {
                    let remaining = self.sequence.length().saturating_sub(self.position);
                    (remaining, Some(remaining))
                }
            }

            impl<'data, Element: $shape<'data> + Copy> ExactSizeIterator
                for $iterator<'data, Element>
            {
            }

            impl<'data, Element: $shape<'data> + Copy> FusedIterator
                for $iterator<'data, Element>
            {
            }
        )*
    };
}

sequences! {
    Sequence SequenceElements of Shape;
    Rows RowElements of Row;
}

impl<'data, Element: Shape<'data> + Copy> Sequence<'data, Element> {
    const STRIDE: usize = 1;

    fn open(object: Object<'data>) -> Result<Self> {
        let elements = match object {
            Object::Package(_) => Elements::open(object)?,
            Object::Uninitialized => return Err(Error::UninitializedValue),
            _ => return Ok(Self::remaining(Elements::single(object))),
        };
        Ok(Self::remaining(match elements.peek() {
            None | Some(Object::Package(_)) => elements,
            Some(_) if Element::IS_PACKAGE => Elements::single(object),
            Some(_) => elements,
        }))
    }

    fn write(element: &Element, writer: &mut Writer<'_>) -> Result<()> {
        element.declare(writer)
    }

    #[must_use]
    pub const fn length(&self) -> usize {
        match self.source {
            Source::Supplied(elements) => elements.len(),
            Source::Delivered(elements) => elements.length(),
        }
    }

    #[must_use]
    pub fn get(&self, position: usize) -> Option<Result<Element>> {
        match self.source {
            Source::Supplied(elements) => elements.get(position).copied().map(Ok),
            Source::Delivered(mut elements) => (position < elements.length()).then(|| {
                elements.skip(position);
                elements.take()
            }),
        }
    }
}

impl<'data, Element: Row<'data> + Copy> Rows<'data, Element> {
    const STRIDE: usize = Element::WIDTH;

    fn open(object: Object<'data>) -> Result<Self> {
        Elements::open(object).map(Self::remaining)
    }

    fn write(element: &Element, writer: &mut Writer<'_>) -> Result<()> {
        element.spread(writer)
    }

    #[must_use]
    pub const fn length(&self) -> usize {
        match self.source {
            Source::Supplied(elements) => elements.len(),
            Source::Delivered(elements) => match elements.length().checked_div(Element::WIDTH) {
                Some(length) => length,
                None => 0,
            },
        }
    }

    #[must_use]
    pub fn get(&self, position: usize) -> Option<Result<Element>> {
        match self.source {
            Source::Supplied(elements) => elements.get(position).copied().map(Ok),
            Source::Delivered(mut elements) => (position < self.length()).then(|| {
                elements.skip(position.saturating_mul(Element::WIDTH));
                Element::gather(elements)
            }),
        }
    }
}
