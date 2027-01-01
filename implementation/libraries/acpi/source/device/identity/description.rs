// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Descriptions: the names and slot numbers of devices that are meant for people.

use core::fmt::{self, Display, Formatter};

use crate::foundation::error::Result;
use crate::foundation::text::{Text, WideText};
use crate::foundation::writer::Writer;
use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::{Shape, package, terms};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caption<'data> {
    Wide(WideText<'data>),
    Plain(Text<'data>),
}

impl Display for Caption<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wide(text) => Display::fmt(text, formatter),
            Self::Plain(text) => Display::fmt(text, formatter),
        }
    }
}

impl<'data> Shape<'data> for Caption<'data> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        match object {
            Object::String(text) => Ok(Self::Plain(text)),
            _ => object.read().map(Self::Wide),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::Wide(text) => text.declare(writer),
            Self::Plain(text) => text.declare(writer),
        }
    }
}

terms!(Caption<'data>,);

package! {
    pub struct LocalizedCaption<'data> {
        language: Text<'data>,
        text: Caption<'data>,
    }
}

interface! {
    Device {
        description<'machine>() -> Caption<'machine> = b"_STR",
        localized_descriptions<'machine>() -> Sequence<'machine, LocalizedCaption<'machine>>
            = b"_MLS",
        logical_name<'machine>() -> Text<'machine> = b"_DDN",
        slot_number() -> u32 = b"_SUN",
    }
}
