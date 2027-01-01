// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The three tables that a hypervisor writes for its guests: WAET, STAO and XENV.

use crate::foundation::bits::bits;
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::text::Text;
use crate::table::system::header::Description;

record! {
    pub struct EmulatedDevices {
        flags: EmulatedDeviceFlags,
    }
}

impl Description<'_> for EmulatedDevices {
    const SIGNATURE: [u8; 4] = *b"WAET";
    const REVISION: u8 = 1;
}

bits! {
    pub struct EmulatedDeviceFlags: u32 {
        clock_needs_no_acknowledgement: bool = 0,
        timer_needs_one_read: bool = 1,
    }
}

record! {
    pub struct HiddenDevices<'data> {
        hides_console: bool,
        paths: List<'data, Text<'data>>,
    }
}

impl<'data> Description<'data> for HiddenDevices<'data> {
    const SIGNATURE: [u8; 4] = *b"STAO";
    const REVISION: u8 = 1;
}

record! {
    pub struct HypervisorEnvironment {
        grant_table_address: u64,
        grant_table_length: u64,
        interrupt: u32,
        flags: HypervisorInterruptFlags,
    }
}

impl Description<'_> for HypervisorEnvironment {
    const SIGNATURE: [u8; 4] = *b"XENV";
    const REVISION: u8 = 1;
}

bits! {
    pub struct HypervisorInterruptFlags: u8 {
        is_edge_triggered: bool = 0,
        is_active_low: bool = 1,
    }
}
