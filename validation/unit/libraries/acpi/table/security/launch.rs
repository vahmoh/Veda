// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the dynamic root of trust table and its three trailing lists.

use acpi::foundation::list::List;
use acpi::table::security::launch::{
    MeasuredLaunch, MeasuredLaunchFlags, MeasuredResource, MeasuredResourceExtent,
    MeasuredResourceKind,
};

use crate::{assert_table, codes, positions, seal, wire};

#[test]
fn a_launch_is_described_completely() {
    let resources = [MeasuredResource {
        extent: MeasuredResourceExtent {
            length: 0x00FF_FFFF_FFFF_FFFF,
            kind: MeasuredResourceKind::SensitivePort,
            forbids_reading: true,
        },
        address: 0x60,
    }];
    let expected = MeasuredLaunch {
        entry_address: 1,
        entry_length: 2,
        protected_entry_point: 3,
        long_entry_point: 4,
        exit_address: 5,
        log_address: 6,
        log_length: 7,
        architecture_address: 8,
        flags: MeasuredLaunchFlags {
            allows_access_by_namespace: true,
            runs_gap_code_on_resume: false,
            runs_gap_code_on_exit: true,
            records_authorities_last: true,
        },
        validated_tables: List::new(&[0x1000, 0x2000]),
        resources: List::new(&resources),
        platform_identifier: b"sixteen letters!",
    };
    let content = wire![
        1_u64,
        2_u64,
        3_u32,
        4_u64,
        5_u64,
        6_u64,
        7_u32,
        8_u64,
        0xD_u32,
        2_u32,
        0x1000_u64,
        0x2000_u64,
        1_u32,
        [0xFF_u8; 7],
        0x82_u8,
        0x60_u64,
        16_u32,
        b"sixteen letters!",
    ];
    assert_table(&expected, &seal(*b"DRTM", 1, &content));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        MeasuredResourceKind: u8 {
            Memory = 0,
            SensitiveMemory = 1,
            SensitivePort = 2,
            SensitiveConfiguration = 3,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        MeasuredResourceExtent {
            length = 0..=55,
            kind = 56..=57,
            forbids_reading = 63,
        }
    }
}
