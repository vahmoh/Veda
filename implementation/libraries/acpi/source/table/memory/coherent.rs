// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The coherent device attribute table (CDAT), which a device presents about its memory.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::checksum;
use crate::foundation::error::Result;
use crate::foundation::layout::{Layout, patch};
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::{Span, record};
use crate::foundation::variant::{Frame, tagged};
use crate::foundation::writer::Writer;
use crate::table::memory::attribute::{LocalityFlags, LocalityMeasure, MemorySideCacheAttributes};

const CHECKSUM_POSITION: usize = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoherentAttributes<'data> {
    pub revision: u8,
    pub sequence: u32,
    pub structures: List<'data, CoherentStructure<'data>>,
}

record! {
    struct EncodedAttributes<'data> in Span<u32, 0> {
        _: 4,
        revision: u8,
        _: 7,
        sequence: u32,
        structures: List<'data, CoherentStructure<'data>>,
    }
}

impl<'data> Layout<'data> for CoherentAttributes<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let mut ahead = reader.clone();
        let encoded: EncodedAttributes<'data> = ahead.read()?;
        let length = ahead.position().saturating_sub(reader.position());
        checksum::verify(reader.clone().take(length)?)?;
        *reader = ahead;
        Ok(Self {
            revision: encoded.revision,
            sequence: encoded.sequence,
            structures: encoded.structures,
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.nest(writer.position(), |writer| {
            writer.write(&EncodedAttributes {
                revision: self.revision,
                sequence: self.sequence,
                structures: self.structures,
            })?;
            let checksum = checksum::complement(writer.written());
            patch(writer, CHECKSUM_POSITION, &checksum)
        })
    }
}

tagged! {
    pub enum CoherentStructure<'data> in Frame<u8, 1, u16> {
        MemoryAffinity(CoherentMemoryAffinity) = 0,
        Locality(CoherentLocality) = 1,
        SideCache(CoherentSideCache) = 2,
        Initiator(CoherentInitiator) = 3,
        MemoryKind(CoherentMemoryKind) = 4,
        Switch(CoherentSwitch<'data>) = 5,
    }
}

record! {
    pub struct CoherentMemoryAffinity {
        _: 4,
        handle: u8,
        flags: CoherentMemoryFlags,
        _: 2,
        address: u64,
        length: u64,
    }
}

bits! {
    pub struct CoherentMemoryFlags: u8 {
        is_persistent: bool = 2,
        is_shareable: bool = 3,
        is_read_only: bool = 6,
    }
}

record! {
    pub struct CoherentLocality {
        _: 4,
        handle: u8,
        flags: LocalityFlags,
        measure: LocalityMeasure,
        _: 1,
        base_unit: u64,
        entries: [u16; 3],
        _: 2,
    }
}

record! {
    pub struct CoherentSideCache {
        _: 4,
        handle: u8,
        _: 3,
        size: u64,
        attributes: MemorySideCacheAttributes,
    }
}

record! {
    pub struct CoherentInitiator {
        _: 4,
        flags: CoherentInitiatorFlags,
        handle: u8,
        _: 2,
    }
}

bits! {
    pub struct CoherentInitiatorFlags: u8 {
        has_memory: bool = 0,
    }
}

record! {
    pub struct CoherentMemoryKind {
        _: 4,
        handle: u8,
        kind: FirmwareMemoryKind,
        _: 2,
        offset: u64,
        length: u64,
    }
}

enumeration! {
    pub enum FirmwareMemoryKind: u8 {
        Conventional = 0,
        SpecificPurpose = 1,
        Reserved = 2,
    }
}

record! {
    pub struct CoherentSwitch<'data> {
        _: 4,
        measure: LocalityMeasure,
        _: 3,
        base_unit: u64,
        routes: List<'data, CoherentRoute>,
    }
}

record! {
    pub struct CoherentRoute {
        first_port: u16,
        second_port: u16,
        value: u16,
        _: 2,
    }
}
