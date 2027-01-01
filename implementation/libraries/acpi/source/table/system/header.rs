// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The header of almost every table, and the table that joins it to typed content.

use core::ops::RangeInclusive;

use crate::foundation::checksum;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{Layout, patch};
use crate::foundation::reader::Reader;
use crate::foundation::record::{Body, record};
use crate::foundation::text::FixedText;
use crate::foundation::writer::Writer;

pub const HEADER_LENGTH: usize = 36;

pub(crate) type Content = Body<HEADER_LENGTH>;

const LENGTH_POSITION: usize = 4;
const CHECKSUM_POSITION: usize = 9;

record! {
    pub struct Header {
        signature: FixedText<4>,
        length: u32,
        revision: u8,
        checksum: u8,
        identity: Identity,
    }
}

record! {
    pub struct Identity {
        manufacturer: FixedText<6>,
        product: FixedText<8>,
        product_revision: u32,
        creator: FixedText<4>,
        creator_revision: u32,
    }
}

impl Header {
    pub fn bytes<'data>(&self, reader: &mut Reader<'data>) -> Result<Reader<'data>> {
        let length = usize::try_from(self.length).map_err(|_| reader.unexpected_end())?;
        if length < HEADER_LENGTH {
            return Err(reader.invalid_structure());
        }
        reader.split(length)
    }

    #[must_use]
    pub fn introduces<'data, Content: Description<'data>>(&self) -> bool {
        self.names::<Content>() && Content::REVISIONS.contains(&self.revision)
    }

    fn names<'data, Content: Description<'data>>(&self) -> bool {
        let signature = self.signature.bytes();
        signature == Content::SIGNATURE || Content::SYNONYMS.contains(&signature)
    }
}

pub trait Description<'data>: Layout<'data> {
    const SIGNATURE: [u8; 4];
    const SYNONYMS: &'static [[u8; 4]] = &[];
    const REVISION: u8;
    const REVISIONS: RangeInclusive<u8> = 0..=u8::MAX;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Table<Content> {
    pub revision: u8,
    pub identity: Identity,
    pub content: Content,
}

impl<Content> Table<Content> {
    #[must_use]
    pub const fn new<'data>(identity: Identity, content: Content) -> Self
    where
        Content: Description<'data>,
    {
        Self {
            revision: Content::REVISION,
            identity,
            content,
        }
    }

    pub fn parse<'data>(bytes: &'data [u8]) -> Result<Self>
    where
        Content: Description<'data>,
    {
        Reader::new(bytes).read()
    }

    pub fn parse_unverified<'data>(bytes: &'data [u8]) -> Result<Self>
    where
        Content: Description<'data>,
    {
        Self::interpret(&mut Reader::new(bytes)).map(|(table, _)| table)
    }

    fn interpret<'data>(reader: &mut Reader<'data>) -> Result<(Self, &'data [u8])>
    where
        Content: Description<'data>,
    {
        let mut ahead = reader.clone();
        let header: Header = reader.clone().read()?;
        if !header.names::<Content>() {
            return Err(Error::SignatureMismatch);
        }
        if !header.introduces::<Content>() {
            return Err(Error::Unsupported);
        }
        let bytes = header.bytes(&mut ahead)?.remaining();
        let mut content = Reader::new(bytes);
        content.skip(HEADER_LENGTH)?;
        let content = content.read();
        let table = Self {
            revision: header.revision,
            identity: header.identity,
            content: content.map_err(|error| error.displaced_by(reader.position()))?,
        };
        *reader = ahead;
        Ok((table, bytes))
    }
}

impl<'data, Content: Description<'data>> Layout<'data> for Table<Content> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let mut ahead = reader.clone();
        let (table, bytes) = Self::interpret(&mut ahead)?;
        checksum::verify(bytes)?;
        *reader = ahead;
        Ok(table)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        if !Content::REVISIONS.contains(&self.revision) {
            return Err(Error::ValueOutOfRange);
        }
        writer.nest(writer.position(), |writer| {
            writer.write(&Header {
                signature: FixedText::new(Content::SIGNATURE),
                length: 0,
                revision: self.revision,
                checksum: 0,
                identity: self.identity,
            })?;
            writer.write(&self.content)?;
            patch(writer, LENGTH_POSITION, &u32::try_from(writer.position())?)?;
            let checksum = checksum::complement(writer.written());
            patch(writer, CHECKSUM_POSITION, &checksum)
        })
    }
}
