// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The simple boot flag table (BOOT), which locates the byte that records how the last boot went.

use crate::foundation::bits::bits;
use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct BootFlag {
        clock_memory_index: u8,
        _: 3,
    }
}

impl Description<'_> for BootFlag {
    const SIGNATURE: [u8; 4] = *b"BOOT";
    const REVISION: u8 = 1;
}

bits! {
    pub struct BootFlagRegister: u8 {
        is_configured_by_system: bool = 0,
        is_booting: bool = 1,
        needs_diagnostics: bool = 2,
        has_odd_parity: bool = 7,
    }
}
