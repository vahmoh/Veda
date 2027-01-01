// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the simple boot flag.

use acpi::table::firmware::boot::{BootFlag, BootFlagRegister};

use crate::{assert_encoding, assert_table, seal};

#[test]
fn the_flag_is_located() {
    let expected = BootFlag {
        clock_memory_index: 0x44,
    };
    assert_table(&expected, &seal(*b"BOOT", 1, &[0x44, 0, 0, 0]));
    let register = BootFlagRegister {
        is_configured_by_system: true,
        is_booting: false,
        needs_diagnostics: true,
        has_odd_parity: true,
    };
    assert_encoding(&register, &[0x85]);
}
