// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the memory range and region mapping table.

use acpi::foundation::list::List;
use acpi::table::memory::region::{
    MemoryRegionFlags, MemoryRegionRange, MemoryRegionStructure, MemoryRegionValidity,
    MemoryRegions,
};

use crate::{assert_table, seal, wire};

#[test]
fn ranges_carry_region_identifiers() {
    let structures = [MemoryRegionStructure::Range(MemoryRegionRange {
        address: 0x1_0000_0000,
        length: 0x8000_0000,
        validity: MemoryRegionValidity {
            has_local_region: true,
            has_remote_region: true,
        },
        local_region: 1,
        remote_region: 2,
        registers: b"register",
    })];
    let content = wire![
        [4_u8, 1],
        [0_u8; 26],
        0_u16,
        40_u16,
        0_u32,
        0x1_0000_0000_u64,
        0x8000_0000_u64,
        3_u16,
        [1_u8, 2],
        0_u32,
        b"register",
    ];
    let expected = MemoryRegions {
        maximum_regions: 4,
        flags: MemoryRegionFlags {
            is_assigned_by_system: true,
        },
        structures: List::new(&structures),
    };
    assert_table(&expected, &seal(*b"MRRM", 1, &content));
}
