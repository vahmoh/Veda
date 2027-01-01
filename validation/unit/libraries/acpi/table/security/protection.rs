// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the protection range table and of the registers it locates.

use acpi::foundation::list::List;
use acpi::table::security::protection::{
    ProtectionBase, ProtectionLimit, ProtectionRanges, ProtectionUnit,
};

use crate::{assert_encoding, assert_table, positions, seal, wire};

#[test]
fn every_unit_has_its_registers() {
    let units = [
        ProtectionUnit {
            flags: 0,
            range_registers: List::new(&[0x1000, 0x1010]),
        },
        ProtectionUnit {
            flags: 1,
            range_registers: List::default(),
        },
    ];
    let expected = ProtectionRanges {
        flags: 0,
        units: List::new(&units),
        serialization_registers: List::new(&[0x2000]),
    };
    let content = wire![
        0_u32, 2_u32, 0_u32, 2_u32, 0x1000_u64, 0x1010_u64, 1_u32, 0_u32, 1_u32, 0x2000_u64,
    ];
    assert_table(&expected, &seal(*b"DTPR", 1, &content));
}

#[test]
fn registers_count_in_megabytes() {
    let base = ProtectionBase {
        is_read_only: false,
        is_disabled: true,
        megabyte: 0x800,
    };
    assert_encoding(&base, &0x8000_0010_u64.to_le_bytes());
    let limit = ProtectionLimit {
        is_read_only: true,
        megabyte: 0xFFF,
    };
    assert_encoding(&limit, &0xFFF0_0008_u64.to_le_bytes());
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ProtectionBase {
            is_read_only = 3,
            is_disabled = 4,
            megabyte = 20..=63,
        }
    }
}
