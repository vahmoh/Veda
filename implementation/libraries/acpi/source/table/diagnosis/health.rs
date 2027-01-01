// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The platform health assessment table (PHAT) of firmware versions and device health.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::{Span, record};
use crate::foundation::text::FixedText;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

pub const RESET_REASON: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x7A01_4CE2_F263_4B77_B88A_E633_6B78_2C14);

record! {
    pub struct PlatformHealth<'data> {
        records: List<'data, HealthRecord<'data>>,
    }
}

impl<'data> Description<'data> for PlatformHealth<'data> {
    const SIGNATURE: [u8; 4] = *b"PHAT";
    const REVISION: u8 = 1;
}

tagged! {
    pub enum HealthRecord<'data> in Frame<u16, 0, u16> {
        Versions(FirmwareVersions<'data>) = 0,
        Device(DeviceHealth<'data>) = 1,
    }
}

record! {
    pub struct FirmwareVersions<'data> {
        _: 4,
        revision: u8 = 1,
        _: 3,
        let count: u32 = components,
        components: List<'data, ComponentVersion>[count],
    }
}

record! {
    pub struct ComponentVersion {
        component: UniversallyUniqueIdentifier,
        version: u64,
        producer: FixedText<4>,
    }
}

record! {
    pub struct DeviceHealth<'data> {
        _: 4,
        revision: u8 = 1,
        _: 2,
        health: Health,
        device: UniversallyUniqueIdentifier,
        let data_offset: u32 = at data,
        device_path: &'data [u8][until data_offset],
        data: &'data [u8][at data_offset],
    }
}

impl<'data> DeviceHealth<'data> {
    pub fn reset_reason(&self) -> Result<Option<ResetReason<'data>>> {
        if self.device == RESET_REASON {
            Reader::new(self.data).read().map(Some)
        } else {
            Ok(None)
        }
    }
}

enumeration! {
    pub enum Health: u8 {
        ErrorsFound = 0,
        NoErrorsFound = 1,
        Undetermined = 2,
        Advisory = 3,
    }
}

record! {
    pub struct ResetReason<'data> {
        supported_sources: ResetSources,
        source: ResetSources,
        initiator: ResetInitiator,
        cause: ResetCause,
        let count: u16 = details,
        details: List<'data, ResetDetail<'data>>[count],
    }
}

bits! {
    pub struct ResetSources: u8 {
        is_unknown: bool = 0,
        is_hardware: bool = 1,
        is_firmware: bool = 2,
        is_software: bool = 3,
        is_supervisor: bool = 4,
    }
}

enumeration! {
    pub enum ResetInitiator: u8 {
        Undetermined = 0,
        OperatingSystem = 1,
        Hypervisor = 2,
    }
}

enumeration! {
    pub enum ResetCause: u8 {
        Undetermined = 0,
        ColdBoot = 1,
        ColdReset = 2,
        WarmReset = 3,
        Update = 4,
        Unexpected = 0x20,
        Fault = 0x21,
        Timeout = 0x22,
        Overheating = 0x23,
        PowerLoss = 0x24,
        PowerButton = 0x25,
    }
}

record! {
    pub struct ResetDetail<'data> in Span<u16, 16> {
        vendor: UniversallyUniqueIdentifier,
        _: 2,
        revision: u16,
        data: &'data [u8],
    }
}
