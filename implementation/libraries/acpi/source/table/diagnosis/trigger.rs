// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The platform debug trigger table (PDTT), which lists channels that collect debug data.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::table::system::header::{Content, Description};

record! {
    pub struct DebugTriggers<'data> in Content {
        let count: u8 = triggers,
        _: 3,
        let offset: u32 = at triggers,
        triggers: List<'data, DebugTrigger>[count .. at offset],
    }
}

impl<'data> Description<'data> for DebugTriggers<'data> {
    const SIGNATURE: [u8; 4] = *b"PDTT";
    const REVISION: u8 = 0;
}

record! {
    pub struct DebugTrigger {
        channel: u8,
        flags: TriggerFlags,
    }
}

bits! {
    pub struct TriggerFlags: u8 {
        is_for_running_system: bool = 0,
        awaits_completion: bool = 1,
        precedes_crash_dump: bool = 2,
    }
}

enumeration! {
    pub enum TriggerCommand: u32 {
        Execute = 0,
        ExecuteWithData = 1,
    }
}
