// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The diagnostic dump and reset interface (AGDI), a signal that forces a dump on Arm.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct DiagnosticDump {
        flags: DumpFlags,
        _: 3,
        delegated_event: u32,
        interrupt: u32,
    }
}

impl Description<'_> for DiagnosticDump {
    const SIGNATURE: [u8; 4] = *b"AGDI";
    const REVISION: u8 = 0;
}

bits! {
    pub struct DumpFlags: u8 {
        signal: DumpSignal = 0..=1,
    }
}

enumeration! {
    pub enum DumpSignal: u8 {
        DelegatedException = 0,
        Interrupt = 1,
        Both = 2,
    }
}
