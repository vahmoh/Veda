// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the translation units of LoongArch platforms.

use acpi::foundation::address::PeripheralAddress;
use acpi::foundation::list::List;
use acpi::table::device::isolation::{
    IsolationEntry, IsolationEntryKind, IsolationInterrupt, IsolationStructure, IsolationUnit,
    IsolationUnitFlags, IsolationUnits,
};

use crate::{assert_table, seal, wire};

#[test]
fn units_list_their_devices() {
    let entries = [
        IsolationEntry {
            kind: IsolationEntryKind::RangeStart,
            flags: 1,
            device: PeripheralAddress::default(),
        },
        IsolationEntry {
            kind: IsolationEntryKind::RangeEnd,
            flags: 0,
            device: PeripheralAddress {
                function: 7,
                device: 31,
                bus: 1,
            },
        },
    ];
    let units = [IsolationStructure::Unit(IsolationUnit {
        flags: IsolationUnitFlags {
            is_express_device: true,
            has_domain: false,
            includes_all: true,
        },
        segment: 1,
        physical_address_size: 48,
        virtual_address_size: 47,
        page_levels: 4,
        page_sizes: 0x4000,
        device: 5,
        address: 6,
        length: 7,
        interrupt_kind: IsolationInterrupt::Wire,
        interrupt: 8,
        domain: 9,
        maximum_devices: 10,
        entries: List::new(&entries),
    })];
    let content = wire![
        1_u16,
        48_u16,
        0_u64,
        [0_u16, 80].map(u16::to_le_bytes).concat(),
        5_u32,
        [1_u16, 48, 47, 4].map(u16::to_le_bytes).concat(),
        0x4000_u64,
        5_u32,
        6_u64,
        7_u32,
        [1_u8, 0, 0, 0],
        8_u32,
        9_u32,
        10_u32,
        2_u32,
        64_u32,
        [1_u8, 8, 1, 0, 0, 0, 0, 0],
        [2_u8, 8, 0, 0, 0, 0, 0xFF, 1],
    ];
    let expected = IsolationUnits {
        units: List::new(&units),
    };
    assert_table(&expected, &seal(*b"IOVT", 1, &content));
}
