// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the memory attribute table: proximity, latency matrices and memory side caches.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::table::memory::attribute::{
    AttributeStructure, LocalityAttributes, LocalityFlags, LocalityMeasure, LocalityValue,
    MemoryAttributes, MemoryHierarchy, MemorySideCache, MemorySideCacheAddressing,
    MemorySideCacheAssociativity, MemorySideCacheAttributes, MemorySideCacheWritePolicy,
    ProximityAttributes, ProximityFlags,
};

use crate::{assert_table, codes, positions, refuse, seal, wire};

#[test]
fn every_structure_survives_the_trip() {
    let (initiators, targets, entries, handles) = ([0, 1], [0, 1, 2], [1, 2, 3, 4, 5, 6], [17]);
    let structures = [
        AttributeStructure::Proximity(ProximityAttributes {
            flags: ProximityFlags {
                has_initiator: true,
                has_memory: true,
                is_reserved: false,
            },
            initiator: 1,
            memory: 2,
            address: 0x1_0000_0000,
            length: 0x4000_0000,
        }),
        AttributeStructure::Locality(LocalityAttributes {
            flags: LocalityFlags {
                hierarchy: MemoryHierarchy::SecondCache,
                has_minimum_transfer: true,
                is_random: true,
            },
            measure: LocalityMeasure::ReadBandwidth,
            minimum_transfer_exponent: 6,
            base_unit: 100,
            initiators: List::new(&initiators),
            targets: List::new(&targets),
            entries: List::new(&entries),
        }),
        AttributeStructure::Cache(MemorySideCache {
            memory: 1,
            size: 0x1_0000_0000,
            attributes: MemorySideCacheAttributes {
                level_count: 1,
                level: 1,
                associativity: MemorySideCacheAssociativity::DirectMapped,
                write_policy: MemorySideCacheWritePolicy::WriteBack,
                line_size: 64,
            },
            addressing: MemorySideCacheAddressing::ExtendedLinear,
            handles: List::new(&handles),
        }),
    ];
    let content = wire![
        0_u32,
        0_u32,
        40_u32,
        3_u16,
        0_u16,
        1_u32,
        2_u32,
        0_u32,
        0x1_0000_0000_u64,
        0x4000_0000_u64,
        1_u32,
        64_u32,
        [0x32_u8, 4, 6, 0],
        2_u32,
        3_u32,
        0_u32,
        100_u64,
        0_u32,
        1_u32,
        0_u32,
        1_u32,
        2_u32,
        [1_u16, 2, 3, 4, 5, 6].map(u16::to_le_bytes).concat(),
        2_u32,
        34_u32,
        1_u32,
        0_u32,
        0x1_0000_0000_u64,
        0x0040_1111_u32,
        1_u16,
        1_u16,
        17_u16,
    ];
    let expected = MemoryAttributes {
        structures: List::new(&structures),
    };
    assert_table(&expected, &seal(*b"HMAT", 2, &content));
}

const fn latency(picoseconds: u64) -> LocalityValue {
    LocalityValue::Latency { picoseconds }
}

const fn bandwidth(megabytes_per_second: u64) -> LocalityValue {
    LocalityValue::Bandwidth {
        megabytes_per_second,
    }
}

#[test]
fn entries_are_multiples_of_their_unit() {
    let (initiators, targets) = ([4, 7], [1, 4, 9]);
    let entries = [1, 2, 0, 0xFFFE, 0xFFFF, 3];
    let attributes = LocalityAttributes {
        base_unit: 100,
        initiators: List::new(&initiators),
        targets: List::new(&targets),
        entries: List::new(&entries),
        ..LocalityAttributes::default()
    };
    for (initiator, target, expected) in [
        (4, 1, latency(100)),
        (4, 4, latency(200)),
        (4, 9, LocalityValue::Unreported),
        (7, 1, latency(6_553_400)),
        (7, 4, LocalityValue::Unreachable),
        (7, 9, latency(300)),
        (1, 4, LocalityValue::Unreported),
        (4, 7, LocalityValue::Unreported),
    ] {
        let value = attributes.value(2, initiator, target);
        assert_eq!(value, expected, "{initiator} {target}");
    }
}

#[test]
fn every_measure_has_its_unit() {
    let latencies = [
        LocalityMeasure::AccessLatency,
        LocalityMeasure::ReadLatency,
        LocalityMeasure::WriteLatency,
    ];
    let bandwidths = [
        LocalityMeasure::AccessBandwidth,
        LocalityMeasure::ReadBandwidth,
        LocalityMeasure::WriteBandwidth,
    ];
    let unknown = LocalityMeasure::Unknown(6);
    let values = |measure: LocalityMeasure| {
        [(1000, 7), (0, 7), (u64::MAX, 2)].map(|(unit, entry)| measure.value(unit, entry))
    };
    let amounts = [7000, 0, u64::MAX];
    for (latency_measure, bandwidth_measure) in latencies.into_iter().zip(bandwidths) {
        assert_eq!(values(latency_measure), amounts.map(latency));
        assert_eq!(values(bandwidth_measure), amounts.map(bandwidth));
    }
    assert_eq!(values(unknown), [LocalityValue::Unreported; 3]);
    for measure in [latencies, bandwidths]
        .concat()
        .into_iter()
        .chain([unknown])
    {
        assert_eq!(measure.value(1000, 0), LocalityValue::Unreported);
        assert_eq!(measure.value(1000, 0xFFFF), LocalityValue::Unreachable);
    }
}

#[test]
fn the_first_revision_counts_in_tenths() {
    let (domains, entries) = ([0, 1], [8, 9, 0, 0xFFFF]);
    let attributes = LocalityAttributes {
        base_unit: 101,
        initiators: List::new(&domains),
        targets: List::new(&domains),
        entries: List::new(&entries),
        ..LocalityAttributes::default()
    };
    let bandwidths = LocalityAttributes {
        measure: LocalityMeasure::ReadBandwidth,
        ..attributes
    };
    for (revision, expected) in [
        (0, [latency(80_800), bandwidth(81), bandwidth(91)]),
        (1, [latency(80_800), bandwidth(81), bandwidth(91)]),
        (2, [latency(808), bandwidth(808), bandwidth(909)]),
        (3, [latency(808), bandwidth(808), bandwidth(909)]),
        (u8::MAX, [latency(808), bandwidth(808), bandwidth(909)]),
    ] {
        let values = [
            attributes.value(revision, 0, 0),
            bandwidths.value(revision, 0, 0),
            bandwidths.value(revision, 0, 1),
        ];
        assert_eq!(values, expected, "{revision}");
        for attributes in [attributes, bandwidths] {
            let value = attributes.value(revision, 1, 0);
            assert_eq!(value, LocalityValue::Unreported);
            let value = attributes.value(revision, 1, 1);
            assert_eq!(value, LocalityValue::Unreachable);
        }
    }
    let coarse = LocalityAttributes {
        base_unit: u64::MAX,
        ..attributes
    };
    assert_eq!(coarse.value(1, 0, 0), latency(u64::MAX));
}

#[test]
fn a_matrix_needs_one_entry_for_each_pair() {
    let (domains, entries) = ([0, 1], [1, 2, 3]);
    let attributes = LocalityAttributes {
        initiators: List::new(&domains),
        targets: List::new(&domains),
        entries: List::new(&entries),
        ..LocalityAttributes::default()
    };
    assert_eq!(refuse(&attributes), Error::ValueOutOfRange);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        MemoryHierarchy: u8 {
            Memory = 0,
            FirstCache = 1,
            SecondCache = 2,
            ThirdCache = 3,
        }
        LocalityMeasure: u8 {
            AccessLatency = 0,
            ReadLatency = 1,
            WriteLatency = 2,
            AccessBandwidth = 3,
            ReadBandwidth = 4,
            WriteBandwidth = 5,
        }
        MemorySideCacheAssociativity: u8 {
            None = 0,
            DirectMapped = 1,
            ComplexIndexing = 2,
        }
        MemorySideCacheWritePolicy: u8 {
            None = 0,
            WriteBack = 1,
            WriteThrough = 2,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ProximityFlags {
            has_initiator = 0,
            has_memory = 1,
            is_reserved = 2,
        }
        MemorySideCacheAttributes {
            level_count = 0..=3,
            level = 4..=7,
            associativity = 8..=11,
            write_policy = 12..=15,
            line_size = 16..=31,
        }
    }
}
