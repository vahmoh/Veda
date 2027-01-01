// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The protection range table (DTPR), which keeps devices out of trusted memory.

use crate::foundation::bits::bits;
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct ProtectionRanges<'data> {
        flags: u32,
        let count: u32 = units,
        units: List<'data, ProtectionUnit<'data>>[count],
        let request_count: u32 = serialization_registers,
        serialization_registers: List<'data, u64>[request_count],
    }
}

impl<'data> Description<'data> for ProtectionRanges<'data> {
    const SIGNATURE: [u8; 4] = *b"DTPR";
    const REVISION: u8 = 1;
}

record! {
    pub struct ProtectionUnit<'data> {
        flags: u32,
        let count: u32 = range_registers,
        range_registers: List<'data, u64>[count],
    }
}

bits! {
    pub struct ProtectionBase: u64 {
        is_read_only: bool = 3,
        is_disabled: bool = 4,
        megabyte: u64 = 20..=63,
    }
}

bits! {
    pub struct ProtectionLimit: u64 {
        is_read_only: bool = 3,
        megabyte: u64 = 20..=63,
    }
}
