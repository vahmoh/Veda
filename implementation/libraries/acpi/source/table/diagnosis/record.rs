// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The boot error record table (BERT), which reports the errors that the previous boot could not.

use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct BootErrorRecord {
        length: u32,
        address: u64,
    }
}

impl Description<'_> for BootErrorRecord {
    const SIGNATURE: [u8; 4] = *b"BERT";
    const REVISION: u8 = 1;
}
