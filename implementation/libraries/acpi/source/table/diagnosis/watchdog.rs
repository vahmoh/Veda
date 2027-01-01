// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The three watchdog tables: actions (WDAT), description (WDDT) and resources (WDRT).

use crate::foundation::address::GenericAddress;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::table::system::header::{Content, Description};

record! {
    pub struct WatchdogActions<'data> in Content {
        _: u32 = 32,
        segment: u16 = 0xFFFF,
        bus: u8 = 0xFF,
        device: u8 = 0xFF,
        function: u8 = 0xFF,
        _: 3,
        period_milliseconds: u32,
        maximum_count: u32,
        minimum_count: u32,
        flags: WatchdogFlags,
        _: 3,
        let count: u32 = steps,
        steps: List<'data, WatchdogStep>[count ..],
    }
}

impl<'data> Description<'data> for WatchdogActions<'data> {
    const SIGNATURE: [u8; 4] = *b"WDAT";
    const REVISION: u8 = 1;
}

bits! {
    pub struct WatchdogFlags: u8 {
        is_enabled: bool = 0,
        stops_in_sleep: bool = 7,
    }
}

record! {
    pub struct WatchdogStep {
        action: WatchdogAction,
        instruction: WatchdogInstruction,
        _: 2,
        register: GenericAddress,
        value: u32,
        mask: u32,
    }
}

enumeration! {
    pub enum WatchdogAction: u8 {
        Reset = 1,
        QueryCurrentCountdown = 4,
        QueryCountdown = 5,
        SetCountdown = 6,
        QueryRunning = 8,
        SetRunning = 9,
        QueryStopped = 10,
        SetStopped = 11,
        QueryReboot = 16,
        SetReboot = 17,
        QueryShutdown = 18,
        SetShutdown = 19,
        QueryStatus = 32,
        SetStatus = 33,
    }
}

bits! {
    pub struct WatchdogInstruction: u8 {
        operation: WatchdogOperation = 0..=6,
        is_register_preserved: bool = 7,
    }
}

enumeration! {
    pub enum WatchdogOperation: u8 {
        ReadValue = 0,
        ReadCountdown = 1,
        WriteValue = 2,
        WriteCountdown = 3,
    }
}

record! {
    pub struct WatchdogDescription {
        specification_version: u16,
        table_version: u16,
        vendor: u16,
        register: GenericAddress,
        maximum_count: u16,
        minimum_count: u16,
        period_milliseconds: u16,
        status: WatchdogStatus,
        capability: WatchdogCapability,
    }
}

impl Description<'_> for WatchdogDescription {
    const SIGNATURE: [u8; 4] = *b"WDDT";
    const REVISION: u8 = 1;
}

bits! {
    pub struct WatchdogStatus: u16 {
        is_available: bool = 0,
        is_active: bool = 1,
        is_owned_by_system: bool = 2,
        was_reset_by_user: bool = 11,
        was_reset_by_watchdog: bool = 12,
        has_lost_power: bool = 13,
        was_reset_by_unknown: bool = 14,
    }
}

bits! {
    pub struct WatchdogCapability: u16 {
        resets_automatically: bool = 0,
        supports_alerts: bool = 1,
    }
}

record! {
    pub struct WatchdogResources {
        control_register: GenericAddress,
        count_register: GenericAddress,
        device_identifier: u16,
        vendor_identifier: u16,
        bus: u8,
        device: u8,
        function: u8,
        segment: u8,
        maximum_count: u16,
        unit: CountUnit,
    }
}

impl Description<'_> for WatchdogResources {
    const SIGNATURE: [u8; 4] = *b"WDRT";
    const REVISION: u8 = 1;
}

enumeration! {
    pub enum CountUnit: u8 {
        Second = 0,
        HundredMilliseconds = 1,
        TenMilliseconds = 2,
    }
}
