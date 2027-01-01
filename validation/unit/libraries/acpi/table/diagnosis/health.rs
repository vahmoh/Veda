// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the platform health assessment table.

use acpi::foundation::error::Error;
use acpi::foundation::identifier::UniversallyUniqueIdentifier;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::foundation::text::FixedText;
use acpi::table::diagnosis::health::{
    ComponentVersion, DeviceHealth, FirmwareVersions, Health, HealthRecord, PlatformHealth,
    RESET_REASON, ResetCause, ResetDetail, ResetInitiator, ResetReason, ResetSources,
};

use crate::{assert_encoding, assert_table, codes, encode, positions, seal, wire};

const COMPONENT: UniversallyUniqueIdentifier = UniversallyUniqueIdentifier::from_bytes([3; 16]);

#[test]
fn versions_and_health_share_the_table() {
    let components = [ComponentVersion {
        component: COMPONENT,
        version: 0x0102_0304_0506_0708,
        producer: FixedText::new(*b"MAKR"),
    }];
    let records = [
        HealthRecord::Versions(FirmwareVersions {
            revision: 1,
            components: List::new(&components),
        }),
        HealthRecord::Device(DeviceHealth {
            revision: 1,
            health: Health::Advisory,
            device: COMPONENT,
            device_path: b"path",
            data: b"details",
        }),
    ];
    let content = wire![
        0_u16,
        40_u16,
        [1_u8, 0, 0, 0],
        1_u32,
        [3_u8; 16],
        0x0102_0304_0506_0708_u64,
        b"MAKR",
        1_u16,
        39_u16,
        [1_u8, 0, 0, 3],
        [3_u8; 16],
        32_u32,
        b"path",
        b"details",
    ];
    let expected = PlatformHealth {
        records: List::new(&records),
    };
    assert_table(&expected, &seal(*b"PHAT", 1, &content));
    assert_eq!(
        RESET_REASON.to_string(),
        "7a014ce2-f263-4b77-b88a-e6336b782c14"
    );
}

#[test]
fn records_have_their_first_revision() {
    assert_eq!(FirmwareVersions::default().revision, 1);
    assert_eq!(DeviceHealth::default().revision, 1);
}

#[test]
fn a_record_without_data_has_no_offset() {
    let record = HealthRecord::Device(DeviceHealth {
        device_path: b"path",
        ..DeviceHealth::default()
    });
    let bytes = wire![1_u16, 32_u16, [1_u8, 0, 0, 0], [0_u8; 16], 0_u32, b"path"];
    assert_encoding(&record, &bytes);
}

#[test]
fn an_offset_beyond_the_record_is_an_error() {
    let bytes = wire![1_u16, 32_u16, [1_u8, 0, 0, 0], [0_u8; 16], 33_u32, b"path"];
    let outcome = Reader::new(&bytes).read::<HealthRecord<'_>>();
    assert_eq!(outcome, Err(Error::UnexpectedEnd { position: 28 }));
}

#[test]
fn the_reason_of_a_reset_is_told() {
    let details = [
        ResetDetail {
            vendor: COMPONENT,
            revision: 0x0100,
            data: b"fan",
        },
        ResetDetail::default(),
    ];
    let expected = ResetReason {
        supported_sources: ResetSources {
            is_hardware: true,
            is_software: true,
            ..ResetSources::default()
        },
        source: ResetSources {
            is_software: true,
            ..ResetSources::default()
        },
        initiator: ResetInitiator::Hypervisor,
        cause: ResetCause::Overheating,
        details: List::new(&details),
    };
    let bytes = wire![
        [0x0A_u8, 0x08, 2, 0x23],
        2_u16,
        [3_u8; 16],
        23_u16,
        0x0100_u16,
        b"fan",
        [0_u8; 16],
        20_u16,
        0_u16,
    ];
    assert_encoding(&expected, &bytes);
    let health = DeviceHealth {
        device: RESET_REASON,
        data: &bytes,
        ..DeviceHealth::default()
    };
    assert_eq!(health.reset_reason(), Ok(Some(expected)));
    assert_eq!(encode(&health).len(), 28 + bytes.len());
}

#[test]
fn other_devices_have_no_reset_reason() {
    let stranger = DeviceHealth {
        device: COMPONENT,
        data: b"details",
        ..DeviceHealth::default()
    };
    assert_eq!(stranger.reset_reason(), Ok(None));
    let truncated = DeviceHealth {
        device: RESET_REASON,
        data: b"four",
        ..DeviceHealth::default()
    };
    let outcome = truncated.reset_reason();
    assert_eq!(outcome, Err(Error::UnexpectedEnd { position: 4 }));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        Health: u8 {
            ErrorsFound = 0,
            NoErrorsFound = 1,
            Undetermined = 2,
            Advisory = 3,
        }
        ResetInitiator: u8 {
            Undetermined = 0,
            OperatingSystem = 1,
            Hypervisor = 2,
        }
        ResetCause: u8 {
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
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ResetSources {
            is_unknown = 0,
            is_hardware = 1,
            is_firmware = 2,
            is_software = 3,
            is_supervisor = 4,
        }
    }
}
