// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the boot error record table.

use acpi::table::diagnosis::record::BootErrorRecord;

use crate::{assert_table, seal, wire};

#[test]
fn the_table_locates_one_region() {
    let bytes = seal(*b"BERT", 1, &wire![0x1000_u32, 0x7FFF_0000_u64]);
    let expected = BootErrorRecord {
        length: 0x1000,
        address: 0x7FFF_0000,
    };
    assert_table(&expected, &bytes);
}
