// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Status: whether a device is there and works, and how the system answers its requests.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::machine::host::Host;
use crate::machine::query::{Device, interface};
use crate::machine::state::Machine;

bits! {
    pub struct DeviceStatus: u32 {
        is_present: bool = 0,
        is_enabled: bool = 1,
        is_visible: bool = 2,
        is_functioning: bool = 3,
        has_battery: bool = 4,
    }
}

impl DeviceStatus {
    pub const COMPLETE: Self = Self {
        is_present: true,
        is_enabled: true,
        is_visible: true,
        is_functioning: true,
        has_battery: true,
    };
}

bits! {
    pub struct MissingResources: u32 {
        lacks_memory: bool = 0,
        lacks_ports: bool = 1,
        lacks_interrupts: bool = 2,
        lacks_buses: bool = 3,
    }
}

enumeration! {
    pub enum StatusEvent: u32 {
        BusCheck = 0x00,
        DeviceCheck = 0x01,
        EjectionRequest = 0x03,
        DisconnectRecovery = 0x0F,
        Shutdown = 0x0100,
        Ejection = 0x0103,
        Insertion = 0x0200,
        Unidentified = 0xFFFF_FFFF,
    }
}

enumeration! {
    pub enum EjectionOutcome: u32 {
        Success = 0x00,
        Failure = 0x01,
        UnrecognizedEvent = 0x02,
        Unsupported = 0x80,
        UsedByApplication = 0x81,
        Busy = 0x82,
        BusyDependency = 0x83,
        InProgress = 0x84,
    }
}

enumeration! {
    pub enum InsertionOutcome: u32 {
        Success = 0x00,
        Failure = 0x01,
        UnrecognizedEvent = 0x02,
        InProgress = 0x80,
        DriverFailure = 0x81,
        Unsupported = 0x82,
    }
}

impl InsertionOutcome {
    const RESOURCE_FAILURE: u32 = 0x90;
}

impl From<MissingResources> for InsertionOutcome {
    fn from(missing: MissingResources) -> Self {
        let bits = missing.to_bits().unwrap_or_default();
        Self::from(Self::RESOURCE_FAILURE | bits)
    }
}

enumeration! {
    pub enum ShutdownOutcome: u32 {
        Success = 0x00,
        Failure = 0x01,
        UnrecognizedEvent = 0x02,
        Denied = 0x80,
        InProgress = 0x81,
        Completed = 0x82,
        Unsupported = 0x83,
    }
}

enumeration! {
    pub enum RecoveryOutcome: u16 {
        Success = 0x00,
        Failure = 0x01,
        UnrecognizedEvent = 0x02,
        Recovered = 0x80,
        Unrecovered = 0x81,
    }
}

bits! {
    pub struct RecoveryStatus: u32 {
        outcome: RecoveryOutcome = 0..=15,
        port: u16 = 16..=31,
    }
}

interface! {
    Device {
        reported_status() -> DeviceStatus = b"_STA",
        report_outcome(event: StatusEvent, status: u32, details: &[u8]) = b"_OST",
    }
}

impl Device {
    pub fn status(self, machine: &mut Machine<'_>, host: &mut dyn Host) -> Result<DeviceStatus> {
        let status = self.reported_status(machine, host)?;
        Ok(status.unwrap_or(DeviceStatus::COMPLETE))
    }
}
