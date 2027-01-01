// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the firmware data table.

use acpi::foundation::address::GenericAddress;
use acpi::table::firmware::data::FirmwareData;

use crate::{assert_table, register, seal};

#[test]
fn the_data_is_located() {
    let expected = FirmwareData {
        address: GenericAddress {
            address: 0x7000_0000,
            ..GenericAddress::ABSENT
        },
    };
    let content = register(0, 0, 0, 0, 0x7000_0000);
    assert_table(&expected, &seal(*b"BDAT", 1, &content));
}
