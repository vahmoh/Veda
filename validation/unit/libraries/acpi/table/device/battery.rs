// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the smart battery table.

use acpi::table::device::battery::BatteryLevels;

use crate::{assert_table, seal, wire};

#[test]
fn three_levels_are_enough() {
    let expected = BatteryLevels {
        warning_milliwatt_hours: 3000,
        low_milliwatt_hours: 2000,
        critical_milliwatt_hours: 1000,
    };
    let content = wire![3000_u32, 2000_u32, 1000_u32];
    assert_table(&expected, &seal(*b"SBST", 1, &content));
}
