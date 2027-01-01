// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Resource templates: the framing that turns a list of descriptors into one self-delimiting buffer.

use crate::bytecode::assembly::Term;
use crate::bytecode::operation::{Argument, Operation};
use crate::foundation::checksum;
use crate::foundation::error::Result;
use crate::foundation::layout::{Layout, length};
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;
use crate::resource::descriptor::{self, Descriptor};

pub(crate) const END: [u8; 2] = [0x79, 0x00];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Template<'data> {
    pub descriptors: List<'data, Descriptor<'data>>,
}

impl<'data> Template<'data> {
    #[must_use]
    pub const fn new(descriptors: &'data [Descriptor<'data>]) -> Self {
        Self {
            descriptors: List::new(descriptors),
        }
    }

    pub fn parse(bytes: &'data [u8]) -> Result<Self> {
        Reader::new(bytes).read()
    }
}

pub fn verify(template: &[u8]) -> Result<()> {
    let mut reader = Reader::new(template);
    reader.read::<Template<'_>>()?;
    let length = reader.position();
    let bytes = template.get(..length).unwrap_or_default();
    match bytes.last() {
        Some(0) => Ok(()),
        _ => checksum::verify(bytes),
    }
}

pub(crate) fn content_length(template: &[u8]) -> Result<usize> {
    let mut reader = Reader::new(template);
    while !reader.is_empty() {
        let position = reader.position();
        let is_end = reader.remaining().first() == END.first();
        descriptor::open(&mut reader)?;
        if is_end {
            return Ok(position);
        }
    }
    if template.is_empty() {
        Ok(0)
    } else {
        Err(reader.unexpected_end())
    }
}

impl<'data> Layout<'data> for Template<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let length = content_length(reader.remaining())
            .map_err(|error| error.displaced_by(reader.position()))?;
        let content = reader.split(length)?;
        reader.skip(END.len().min(reader.remaining().len()))?;
        Ok(Self {
            descriptors: List::from_reader(&content),
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&self.descriptors)?;
        writer.append(&END)
    }
}

impl Term for Template<'_> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        if place == Argument::Bytes {
            return writer.write(self);
        }
        let length = u64::try_from(length(self)?)?;
        Operation::Buffer.of((length, self)).assemble(place, writer)
    }
}
