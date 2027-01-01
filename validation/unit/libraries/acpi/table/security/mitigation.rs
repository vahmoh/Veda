// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the system management mitigations table.

use acpi::table::security::mitigation::{ManagementMitigationFlags, ManagementMitigations};

use crate::{assert_table, seal};

#[test]
fn promises_are_independent() {
    let expected = ManagementMitigations {
        flags: ManagementMitigationFlags {
            uses_fixed_buffers: true,
            validates_nested_pointers: false,
            protects_system_resources: true,
        },
    };
    assert_table(&expected, &seal(*b"WSMT", 1, &[5, 0, 0, 0]));
}
