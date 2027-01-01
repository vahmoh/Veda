// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Localities: which proximity domain a device belongs to and how far the other domains are.

use crate::bytecode::field::enclose;
use crate::bytecode::operation::Operation;
use crate::bytecode::token::Token;
use crate::foundation::error::{Error, Result};
use crate::foundation::list::List;
use crate::foundation::writer::Writer;
use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::shape::{Shape, terms};
use crate::table::memory::attribute::AttributeStructure;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalityDistances<'data> {
    pub outward: &'data [u8],
    pub inward: &'data [u8],
}

impl<'data> Shape<'data> for LocalityDistances<'data> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        let distances = object.buffer()?;
        let middle = distances.len().wrapping_shr(1);
        let (outward, inward) = distances.split_at_checked(middle).unwrap_or_default();
        if outward.len() == inward.len() {
            Ok(Self { outward, inward })
        } else {
            Err(Error::UnexpectedType)
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        if self.outward.len() != self.inward.len() {
            return Err(Error::ValueOutOfRange);
        }
        let length = self.outward.len().saturating_add(self.inward.len());
        writer.write(&Token::Operation(Operation::Buffer))?;
        let start = writer.position();
        writer.write(&Token::Integer(length.try_into()?))?;
        writer.append(self.outward)?;
        writer.append(self.inward)?;
        enclose(start, writer)
    }
}

terms!(LocalityDistances<'data>,);

interface! {
    Device {
        proximity_domain() -> u32 = inherited b"_PXM",
        locality_distances<'machine>() -> LocalityDistances<'machine> = b"_SLI",
        memory_attributes<'machine>() -> List<'machine, AttributeStructure<'machine>> = b"_HMA",
        is_cache_coherent() -> bool = inherited b"_CCA",
    }
}
