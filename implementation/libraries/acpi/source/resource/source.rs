// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The source of a resource: the device that provides it, and which one it passes on.

use crate::foundation::error::Result;
use crate::foundation::layout::Layout;
use crate::foundation::reader::Reader;
use crate::foundation::text::Text;
use crate::foundation::writer::Writer;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Source<'data> {
    pub index: u8,
    pub path: Option<Text<'data>>,
}

impl<'data> Layout<'data> for Source<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        Ok(Self {
            index: reader.read()?,
            path: reader.read()?,
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&self.index)?;
        writer.write(&self.path)
    }
}
