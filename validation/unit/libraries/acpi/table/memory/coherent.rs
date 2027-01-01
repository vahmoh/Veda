// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the table that a coherent device presents about itself.

use acpi::foundation::checksum;
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::memory::attribute::{LocalityFlags, LocalityMeasure, MemorySideCacheAttributes};
use acpi::table::memory::coherent::{
    CoherentAttributes, CoherentInitiator, CoherentInitiatorFlags, CoherentLocality,
    CoherentMemoryAffinity, CoherentMemoryFlags, CoherentMemoryKind, CoherentRoute,
    CoherentSideCache, CoherentStructure, CoherentSwitch, FirmwareMemoryKind,
};

use crate::{assert_encoding, codes, wire};

fn check(test: impl FnOnce(&CoherentAttributes<'_>, Vec<u8>)) {
    let routes = [CoherentRoute {
        first_port: 0x100,
        second_port: 0xFFFF,
        value: 25,
    }];
    let structures = [
        CoherentStructure::MemoryAffinity(CoherentMemoryAffinity {
            handle: 1,
            flags: CoherentMemoryFlags {
                is_persistent: true,
                is_shareable: true,
                is_read_only: true,
            },
            address: 2,
            length: 3,
        }),
        CoherentStructure::Locality(CoherentLocality {
            handle: 1,
            flags: LocalityFlags::default(),
            measure: LocalityMeasure::WriteLatency,
            base_unit: 1000,
            entries: [15, 16, 17],
        }),
        CoherentStructure::SideCache(CoherentSideCache {
            handle: 1,
            size: 2,
            attributes: MemorySideCacheAttributes {
                line_size: 64,
                ..MemorySideCacheAttributes::default()
            },
        }),
        CoherentStructure::Initiator(CoherentInitiator {
            flags: CoherentInitiatorFlags { has_memory: true },
            handle: 1,
        }),
        CoherentStructure::MemoryKind(CoherentMemoryKind {
            handle: 1,
            kind: FirmwareMemoryKind::SpecificPurpose,
            offset: 2,
            length: 3,
        }),
        CoherentStructure::Switch(CoherentSwitch {
            measure: LocalityMeasure::AccessLatency,
            base_unit: 1000,
            routes: List::new(&routes),
        }),
    ];
    let mut bytes = wire![
        140_u32,
        [1_u8, 0, 0, 0, 0, 0, 0, 0],
        9_u32,
        [0_u8, 0, 24, 0, 1, 0x4C, 0, 0],
        2_u64,
        3_u64,
        [1_u8, 0, 24, 0, 1, 0, 2, 0],
        1000_u64,
        [15_u16, 16, 17, 0].map(u16::to_le_bytes).concat(),
        [2_u8, 0, 20, 0, 1, 0, 0, 0],
        2_u64,
        0x0040_0000_u32,
        [3_u8, 0, 8, 0, 1, 1, 0, 0],
        [4_u8, 0, 24, 0, 1, 1, 0, 0],
        2_u64,
        3_u64,
        [5_u8, 0, 24, 0, 0, 0, 0, 0],
        1000_u64,
        [0x100_u16, 0xFFFF, 25, 0].map(u16::to_le_bytes).concat(),
    ];
    bytes[5] = checksum::complement(&bytes);
    let expected = CoherentAttributes {
        revision: 1,
        sequence: 9,
        structures: List::new(&structures),
    };
    test(&expected, bytes);
}

#[test]
fn every_structure_survives_the_trip() {
    check(|expected, bytes| {
        assert_encoding(expected, &bytes);
        let displaced = wire![[0xA5_u8; 5], bytes];
        let mut reader = Reader::new(&displaced);
        reader.skip(5).unwrap();
        assert_eq!(reader.read().as_ref(), Ok(expected));
        assert!(reader.is_empty());
    });
}

#[test]
fn the_checksum_covers_the_whole_table() {
    check(|_, sound| {
        for position in 4..sound.len() {
            let mut bytes = sound.clone();
            bytes[position] ^= 0x40;
            let outcome = Reader::new(&bytes).read::<CoherentAttributes<'_>>();
            assert_eq!(outcome, Err(Error::ChecksumMismatch), "{position}");
        }
    });
}

#[test]
fn every_name_has_its_code() {
    codes! {
        FirmwareMemoryKind: u8 {
            Conventional = 0,
            SpecificPurpose = 1,
            Reserved = 2,
        }
    }
}
