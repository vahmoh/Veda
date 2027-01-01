// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The mitigation table (WSMT), by which management code promises to distrust the system.

use crate::foundation::bits::bits;
use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct ManagementMitigations {
        flags: ManagementMitigationFlags,
    }
}

impl Description<'_> for ManagementMitigations {
    const SIGNATURE: [u8; 4] = *b"WSMT";
    const REVISION: u8 = 1;
}

bits! {
    pub struct ManagementMitigationFlags: u32 {
        uses_fixed_buffers: bool = 0,
        validates_nested_pointers: bool = 1,
        protects_system_resources: bool = 2,
    }
}
