// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The storage volume key table (SVKL), which hands disk keys to a virtual machine.

use crate::foundation::bits::enumeration;
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct StorageKeys<'data> {
        let count: u32 = keys,
        keys: List<'data, StorageKey>[count],
    }
}

impl<'data> Description<'data> for StorageKeys<'data> {
    const SIGNATURE: [u8; 4] = *b"SVKL";
    const REVISION: u8 = 1;
}

record! {
    pub struct StorageKey {
        kind: StorageKeyKind,
        format: StorageKeyFormat,
        length: u32,
        address: u64,
    }
}

enumeration! {
    pub enum StorageKeyKind: u16 {
        MainStorage = 0,
    }
}

enumeration! {
    pub enum StorageKeyFormat: u16 {
        RawBinary = 0,
    }
}
