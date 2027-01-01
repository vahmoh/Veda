// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the storage volume key table.

use acpi::foundation::list::List;
use acpi::table::security::key::{StorageKey, StorageKeyFormat, StorageKeyKind, StorageKeys};

use crate::{assert_table, seal, wire};

#[test]
fn keys_are_located() {
    let keys = [
        StorageKey {
            kind: StorageKeyKind::MainStorage,
            format: StorageKeyFormat::RawBinary,
            length: 64,
            address: 0x1000,
        },
        StorageKey {
            kind: StorageKeyKind::Unknown(1),
            format: StorageKeyFormat::Unknown(2),
            length: 3,
            address: 4,
        },
    ];
    let expected = StorageKeys {
        keys: List::new(&keys),
    };
    let content = wire![
        2_u32,
        0_u32,
        64_u32,
        0x1000_u64,
        [1_u8, 0, 2, 0],
        3_u32,
        4_u64,
    ];
    assert_table(&expected, &seal(*b"SVKL", 1, &content));
}
