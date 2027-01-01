// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the unified bus root table and of the three checksummed tables behind it.

use acpi::foundation::error::Error;
use acpi::foundation::layout::Layout;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::device::unified::{
    QueueInterruptFlags, UnifiedBusController, UnifiedBusControllers, UnifiedBusFeatures,
    UnifiedBusMemoryFlags, UnifiedBusMemoryRange, UnifiedBusMode, UnifiedBusPointer,
    UnifiedBusReservedMemory, UnifiedBusRoot, UnifiedBusTableKind, UnifiedBusTranslation,
    UnifiedBusTranslationUnit,
};

use crate::{assert_encoding, assert_table, encode, refuse, seal, wire};

const VENDOR_DATA: [u8; 256] = [0x5A; 256];

fn protect(name: &[u8; 16], content: &[u8]) -> Vec<u8> {
    let length = u32::try_from(content.len() + 32).unwrap();
    let mut table = wire![
        name,
        length,
        [1_u8, 0, 0, 0],
        0_u32,
        0_u32,
        content.to_vec()
    ];
    let words = table.chunks(4).map(|word| {
        let mut bytes = [0; 4];
        bytes[..word.len()].copy_from_slice(word);
        u32::from_le_bytes(bytes)
    });
    let sum = words.fold(0, u32::wrapping_add);
    table[28..32].copy_from_slice(&sum.wrapping_neg().to_le_bytes());
    table
}

#[test]
fn the_root_points_to_other_tables() {
    let tables = [
        UnifiedBusPointer {
            kind: UnifiedBusTableKind::Controllers,
            address: 0x1000,
        },
        UnifiedBusPointer {
            kind: UnifiedBusTableKind::Translation,
            address: 0x2000,
        },
        UnifiedBusPointer {
            kind: UnifiedBusTableKind::ReservedMemory,
            address: 0x3000,
        },
        UnifiedBusPointer {
            kind: UnifiedBusTableKind::Unknown(3),
            address: 0x4000,
        },
    ];
    let content = wire![
        4_u32, 0_u64, 0x1000_u64, 1_u64, 0x2000_u64, 2_u64, 0x3000_u64, 3_u64, 0x4000_u64
    ];
    let expected = UnifiedBusRoot {
        tables: List::new(&tables),
    };
    assert_table(&expected, &seal(*b"UBRT", 1, &content));
}

#[test]
fn controllers_are_described_in_full() {
    let controllers = [UnifiedBusController {
        first_interrupt: 1,
        last_interrupt: 2,
        memory_address: 3,
        memory_size: 4,
        address_bits: 48,
        is_coherent: true,
        translation_unit: 5,
        proximity_domain: 6,
        queue_address: 7,
        queue_size: 8,
        queue_depth: 9,
        queue_interrupt: 10,
        queue_interrupt_flags: QueueInterruptFlags {
            is_edge_triggered: true,
            is_active_low: true,
        },
        identifier: *b"sixteen letters.",
        vendor_data: &VENDOR_DATA,
    }];
    let expected = UnifiedBusControllers {
        first_network_address: 11,
        last_network_address: 12,
        first_entity: 13,
        last_entity: 14,
        features: UnifiedBusFeatures {
            has_register_token: true,
            has_management_transport: true,
        },
        mode: UnifiedBusMode::SuperPod,
        controllers: List::new(&controllers),
        ..UnifiedBusControllers::default()
    };
    let content = wire![
        11_u32,
        12_u32,
        13_u32,
        14_u32,
        [3_u8, 0, 0, 0],
        [1_u16, 1],
        [1_u32, 2],
        [3_u64, 4],
        [48_u8, 1],
        [5_u16, 6, 0],
        [7_u64, 8],
        [9_u16, 10],
        3_u8,
        [0_u8; 59],
        b"sixteen letters.",
        VENDOR_DATA,
    ];
    let bytes = protect(b"ubc\0\0\0\0\0\0\0\0\0\0\0\0\0", &content);
    assert_eq!(bytes.len(), 56 + 384);
    assert_encoding(&expected, &bytes);
}

#[test]
fn translation_units_are_described_in_full() {
    let units = [UnifiedBusTranslationUnit {
        address: 1,
        size: 2,
        proximity_domain: 3,
        performance_monitor_address: 4,
        performance_monitor_size: 5,
        first_token: 6,
        last_token: 7,
        vendor: 8,
        vendor_data: &VENDOR_DATA[..80],
    }];
    let expected = UnifiedBusTranslation {
        units: List::new(&units),
        ..UnifiedBusTranslation::default()
    };
    let content = wire![
        [1_u16, 0, 0, 0],
        [1_u64, 2],
        0_u32,
        [3_u16, 0],
        [4_u64, 5],
        [0_u32, 6, 7],
        [0_u8; 26],
        8_u16,
        &VENDOR_DATA[..80],
    ];
    let bytes = protect(b"ummu\0\0\0\0\0\0\0\0\0\0\0\0", &content);
    assert_eq!(bytes.len(), 40 + 160);
    assert_encoding(&expected, &bytes);
}

#[test]
fn reserved_memory_is_listed_by_range() {
    let ranges = [
        UnifiedBusMemoryRange {
            flags: UnifiedBusMemoryFlags {
                is_identity_mapped: true,
            },
            address: 0x1_0000,
            size: 0x2_0000,
        },
        UnifiedBusMemoryRange::default(),
    ];
    let expected = UnifiedBusReservedMemory {
        ranges: List::new(&ranges),
        ..UnifiedBusReservedMemory::default()
    };
    let content = wire![[2_u16, 0, 0, 0], [1_u64, 0x1_0000, 0x2_0000], [0_u64, 0, 0]];
    let bytes = protect(b"ub_reserved_mem\0", &content);
    assert_encoding(&expected, &bytes);
}

#[test]
fn space_that_is_still_vacant_is_ignored() {
    let sound = protect(b"ummu\0\0\0\0\0\0\0\0\0\0\0\0", &[0; 8]);
    let mut spacious = wire![sound, [0xFF_u8; 24]];
    spacious[16..20].copy_from_slice(&64_u32.to_le_bytes());
    spacious[24..28].copy_from_slice(&24_u32.to_le_bytes());
    let change = 24_u32 + 24;
    let checksum = u32::from_le_bytes(spacious[28..32].try_into().unwrap());
    spacious[28..32].copy_from_slice(&checksum.wrapping_sub(change).to_le_bytes());
    let mut reader = Reader::new(&spacious);
    assert_eq!(reader.read(), Ok(UnifiedBusTranslation::default()));
    assert!(reader.is_empty());
    spacious[24..28].copy_from_slice(&65_u32.to_le_bytes());
    let result = Reader::new(&spacious).read::<UnifiedBusTranslation<'_>>();
    assert!(matches!(result, Err(Error::InvalidStructure { .. })));
}

#[test]
fn damaged_tables_are_refused() {
    let sound = protect(b"ummu\0\0\0\0\0\0\0\0\0\0\0\0", &[0; 8]);
    let read = |bytes: &[u8]| UnifiedBusTranslation::decode(&mut Reader::new(bytes)).err();
    assert_eq!(read(&sound), None);
    for position in 0..sound.len() {
        let mut damaged = sound.clone();
        damaged[position] ^= 0x40;
        assert!(read(&damaged).is_some(), "{position}");
        assert!(read(&sound[..position]).is_some(), "{position}");
    }
    let foreign = protect(b"ubc\0\0\0\0\0\0\0\0\0\0\0\0\0", &[0; 8]);
    assert_eq!(read(&foreign), Some(Error::SignatureMismatch));
}

#[test]
fn vendor_data_fits_its_area() {
    let full = UnifiedBusTranslationUnit {
        vendor_data: &VENDOR_DATA[..80],
        ..UnifiedBusTranslationUnit::default()
    };
    let short = UnifiedBusTranslationUnit {
        vendor_data: &VENDOR_DATA[..3],
        ..full
    };
    let (full, short) = (encode(&full), encode(&short));
    let end = full.len() - 80;
    assert_eq!(short[..end + 3], full[..end + 3]);
    assert_eq!(short[end + 3..], [0; 77]);
    let units = [UnifiedBusTranslationUnit {
        vendor_data: &VENDOR_DATA[..81],
        ..UnifiedBusTranslationUnit::default()
    }];
    let table = UnifiedBusTranslation {
        units: List::new(&units),
        ..UnifiedBusTranslation::default()
    };
    assert_eq!(refuse(&table), Error::ValueOutOfRange);
}
