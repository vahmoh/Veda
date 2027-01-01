// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The root system description pointer (RSDP), where the search for every table begins.

use crate::foundation::checksum;
use crate::foundation::error::{Error, Result};
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::layout::{Layout, patch, size};
use crate::foundation::reader::Reader;
use crate::foundation::text::FixedText;
use crate::foundation::writer::Writer;

pub const FIRMWARE_IDENTIFIER: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x8868_E871_E4F1_11D3_BC22_0080_C73C_8881);

pub const LEGACY_FIRMWARE_IDENTIFIER: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0xEB9D_2D30_2D88_11D3_9A16_0090_273F_C14D);

const SIGNATURE: [u8; 8] = *b"RSD PTR ";
const ALIGNMENT: usize = 16;
const LEGACY_LENGTH: usize = 20;
const LONGEST_LENGTH: usize = 256;
const EXTENDED_REVISION: u8 = 2;
const EXTENDED_LENGTH: u32 = 36;
const CHECKSUM_POSITION: usize = 8;
const EXTENDED_CHECKSUM_POSITION: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RootPointer {
    pub manufacturer: FixedText<6>,
    pub revision: u8,
    pub root_table: u32,
    pub extended_root_table: Option<u64>,
}

impl RootPointer {
    pub(crate) const LENGTHS: [usize; 3] = [LONGEST_LENGTH, 36, LEGACY_LENGTH];

    #[must_use]
    pub fn search(memory: &[u8]) -> Option<(usize, Self)> {
        let mut places = (0..memory.len()).step_by(ALIGNMENT);
        places.find_map(|position| {
            let candidate = memory.get(position..).unwrap_or_default();
            let pointer = Reader::new(candidate).read().ok()?;
            Some((position, pointer))
        })
    }
}

impl Layout<'_> for RootPointer {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let bytes = reader.remaining();
        let mut ahead = reader.clone();
        if ahead.read::<[u8; 8]>()? != SIGNATURE {
            return Err(Error::SignatureMismatch);
        }
        let mut legacy = reader.clone();
        checksum::verify(legacy.take(LEGACY_LENGTH)?)?;
        ahead.skip(size_of::<u8>())?;
        let mut pointer = Self {
            manufacturer: ahead.read()?,
            revision: ahead.read()?,
            root_table: ahead.read()?,
            extended_root_table: None,
        };
        if pointer.revision >= EXTENDED_REVISION {
            let length: u32 = ahead.read()?;
            pointer.extended_root_table = Some(ahead.read()?);
            ahead.skip(size_of::<u32>())?;
            let length = size(length);
            let shortest = ahead.position().saturating_sub(reader.position());
            if !(shortest..=LONGEST_LENGTH).contains(&length) {
                return Err(reader.invalid_structure());
            }
            let complete = bytes.get(..length).ok_or_else(|| reader.unexpected_end())?;
            checksum::verify(complete)?;
        }
        *reader = ahead;
        Ok(pointer)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.nest(writer.position(), |writer| {
            writer.append(&SIGNATURE)?;
            writer.fill(0, size_of::<u8>())?;
            writer.write(&self.manufacturer)?;
            writer.write(&self.revision)?;
            writer.write(&self.root_table)?;
            seal(writer, CHECKSUM_POSITION)?;
            if self.extended_root_table.is_some() != (self.revision >= EXTENDED_REVISION) {
                return Err(Error::ValueOutOfRange);
            }
            let Some(address) = self.extended_root_table else {
                return Ok(());
            };
            writer.write(&EXTENDED_LENGTH)?;
            writer.write(&address)?;
            writer.fill(0, size_of::<u32>())?;
            seal(writer, EXTENDED_CHECKSUM_POSITION)
        })
    }
}

fn seal(writer: &mut Writer<'_>, position: usize) -> Result<()> {
    let checksum = checksum::complement(writer.written());
    patch(writer, position, &checksum)
}
