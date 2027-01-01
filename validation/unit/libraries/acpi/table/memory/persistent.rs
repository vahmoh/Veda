// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the persistent memory table: ranges, mappings, interleaving, regions and hints.

use acpi::foundation::list::List;
use acpi::table::memory::persistent::{
    CONTROL_REGION, ControlRegion, ControlRegionValidity, ControlWindowFlags, ControlWindows,
    DATA_WINDOW_REGION, DataRegion, FlushHints, ModuleHandle, ModuleInterleave, ModuleManagement,
    ModuleMapping, ModuleState, PERSISTENT_MEMORY, PERSISTENT_VIRTUAL_DISC,
    PERSISTENT_VIRTUAL_DISK, PersistenceCapabilities, PersistenceFlags, PersistentMemory,
    PersistentRange, PersistentRangeFlags, PersistentStructure, VOLATILE_MEMORY,
    VOLATILE_VIRTUAL_DISC, VOLATILE_VIRTUAL_DISK,
};

use crate::{assert_table, positions, seal, wire};

const HANDLE: ModuleHandle = ModuleHandle {
    module: 1,
    channel: 2,
    controller: 3,
    socket: 4,
    node: 0x567,
};

const REGION: ControlRegion = ControlRegion {
    index: 1,
    vendor: 2,
    device: 3,
    revision: 4,
    subsystem_vendor: 5,
    subsystem_device: 6,
    subsystem_revision: 7,
    validity: ControlRegionValidity {
        has_manufacturing: true,
    },
    manufacturing_location: 8,
    manufacturing_date: 9,
    serial_number: 10,
    interface: 0x301,
    window_count: 0,
    windows: None,
};

fn encoded_mappings() -> Vec<u8> {
    let persistent = [
        0x79, 0xD3, 0xF0, 0x66, 0xF3, 0xB4, 0x74, 0x40, 0xAC, 0x43, 0x0D, 0x33, 0x18, 0xB7, 0x8C,
        0xDB_u8,
    ];
    let range = wire![1_u16, 6_u16, 0_u32, 2_u32, persistent, 3_u64, 4_u64, 5_u64];
    wire![
        0_u16,
        64_u16,
        range.clone(),
        6_u64,
        0_u16,
        56_u16,
        range,
        1_u16,
        48_u16,
        0x0567_4321_u32,
        [1_u16, 2, 3, 4].map(u16::to_le_bytes).concat(),
        5_u64,
        6_u64,
        7_u64,
        [8_u16, 9, 0x55, 0].map(u16::to_le_bytes).concat(),
        2_u16,
        24_u16,
        1_u16,
        0_u16,
        2_u32,
        256_u32,
        0_u32,
        512_u32,
        3_u16,
        11_u16,
        0_u32,
        b"raw",
    ]
}

fn encoded_regions() -> Vec<u8> {
    let region = wire![
        [1_u16, 2, 3, 4, 5, 6, 7].map(u16::to_le_bytes).concat(),
        [1_u8, 8],
        9_u16,
        0_u16,
        10_u32,
        0x301_u16,
    ];
    wire![
        4_u16,
        32_u16,
        region.clone(),
        0_u16,
        4_u16,
        80_u16,
        region,
        1_u16,
        1_u64,
        2_u64,
        3_u64,
        4_u64,
        5_u64,
        1_u16,
        [0_u8; 6],
        5_u16,
        40_u16,
        1_u16,
        2_u16,
        3_u64,
        4_u64,
        5_u64,
        6_u64,
        6_u16,
        32_u16,
        0x0567_4321_u32,
        2_u16,
        [0_u8; 6],
        1_u64,
        2_u64,
        7_u16,
        16_u16,
        [1_u8, 0, 0, 0],
        5_u32,
        0_u32,
    ]
}

#[test]
fn every_structure_survives_the_trip() {
    let range = PersistentRange {
        index: 1,
        flags: PersistentRangeFlags {
            is_for_addition: false,
            has_domain: true,
            has_location_cookie: true,
        },
        domain: 2,
        kind: PERSISTENT_MEMORY,
        address: 3,
        length: 4,
        attributes: 5,
        location_cookie: Some(6),
    };
    let (offsets, addresses) = ([0, 512], [1, 2]);
    let structures = [
        PersistentStructure::Range(range),
        PersistentStructure::Range(PersistentRange {
            location_cookie: None,
            ..range
        }),
        PersistentStructure::Mapping(ModuleMapping {
            module: HANDLE,
            physical_identifier: 1,
            region_identifier: 2,
            range_index: 3,
            control_region_index: 4,
            region_length: 5,
            region_offset: 6,
            address: 7,
            interleave_index: 8,
            interleave_ways: 9,
            state: ModuleState {
                has_save_failed: true,
                has_flush_failed: true,
                has_health_events: true,
                has_mapping_failed: true,
                ..ModuleState::default()
            },
        }),
        PersistentStructure::Interleave(ModuleInterleave {
            index: 1,
            line_size: 256,
            offsets: List::new(&offsets),
        }),
        PersistentStructure::Management(ModuleManagement { data: b"raw" }),
        PersistentStructure::ControlRegion(REGION),
        PersistentStructure::ControlRegion(ControlRegion {
            window_count: 1,
            windows: Some(ControlWindows {
                size: 1,
                command_offset: 2,
                command_size: 3,
                status_offset: 4,
                status_size: 5,
                flags: ControlWindowFlags { is_buffered: true },
            }),
            ..REGION
        }),
        PersistentStructure::DataRegion(DataRegion {
            control_region_index: 1,
            window_count: 2,
            window_offset: 3,
            window_size: 4,
            capacity: 5,
            first_address: 6,
        }),
        PersistentStructure::FlushHints(FlushHints {
            module: HANDLE,
            addresses: List::new(&addresses),
        }),
        PersistentStructure::Capabilities(PersistenceCapabilities {
            highest_capability: 1,
            capabilities: PersistenceFlags {
                flushes_caches_on_power_loss: true,
                flushes_controllers_on_power_loss: false,
                has_mirroring: true,
            },
        }),
    ];
    let content = wire![0_u32, encoded_mappings(), encoded_regions()];
    let expected = PersistentMemory {
        structures: List::new(&structures),
    };
    assert_table(&expected, &seal(*b"NFIT", 1, &content));
}

#[test]
fn range_kinds_match_the_specification() {
    let kinds = [
        (VOLATILE_MEMORY, "7305944f-fdda-44e3-b16c-3f22d252e5d0"),
        (PERSISTENT_MEMORY, "66f0d379-b4f3-4074-ac43-0d3318b78cdb"),
        (CONTROL_REGION, "92f701f6-13b4-405d-910b-299367e8234c"),
        (DATA_WINDOW_REGION, "91af0530-5d86-470e-a6b0-0a2db9408249"),
        (
            VOLATILE_VIRTUAL_DISK,
            "77ab535a-45fc-624b-5560-f7b281d1f96e",
        ),
        (
            VOLATILE_VIRTUAL_DISC,
            "3d5abd30-4175-87ce-6d64-d2ade523c4bb",
        ),
        (
            PERSISTENT_VIRTUAL_DISK,
            "5cea02c9-4d07-69d3-269f-4496fbe096f9",
        ),
        (
            PERSISTENT_VIRTUAL_DISC,
            "08018188-42cd-bb48-100f-5387d53ded3d",
        ),
    ];
    for (kind, text) in kinds {
        assert_eq!(kind.to_string(), text);
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ModuleHandle {
            module = 0..=3,
            channel = 4..=7,
            controller = 8..=11,
            socket = 12..=15,
            node = 16..=27,
        }
    }
}
