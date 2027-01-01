// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of device status: reported and assumed bits, and the outcomes reported back.

use acpi::device::Device;
use acpi::device::configuration::status::{
    DeviceStatus, EjectionOutcome, InsertionOutcome, MissingResources, RecoveryOutcome,
    RecoveryStatus, ShutdownOutcome, StatusEvent,
};

use crate::{Laboratory, answers, codes, locate, name, positions, recording};

#[test]
fn status_is_reported_or_assumed() {
    let status = DeviceStatus {
        is_present: true,
        is_enabled: false,
        is_visible: true,
        is_functioning: true,
        has_battery: false,
    };
    let recovered = RecoveryStatus {
        outcome: RecoveryOutcome::Recovered,
        port: 0x0123,
    };
    answers! {
        Device, (name("_STA", 0x0D_u8), recording("_OST", 3, 0_u8)),
        reported_status() => status,
        report_outcome(StatusEvent::Ejection, EjectionOutcome::Busy.into(), &[1]) => ();
            "0x103, 0x82, Buffer([01])",
        report_outcome(StatusEvent::DisconnectRecovery, recovered.to_bits().unwrap(), &[]) => ();
            "0xF, 0x1230080, Buffer([])",
    }
    let mut laboratory = Laboratory::with_device(&name("_STA", 0x0D_u8));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    assert_eq!(device.status(&mut machine, host), Ok(status));
    let device = Device::new(locate(&machine, "DEV1"));
    assert_eq!(
        device.status(&mut machine, host),
        Ok(DeviceStatus::COMPLETE)
    );
    assert_eq!(DeviceStatus::COMPLETE.to_bits(), Ok(0x1F));
}

#[test]
fn outcomes_have_the_defined_codes() {
    assert_eq!(u32::from(EjectionOutcome::InProgress), 0x84);
    assert_eq!(u32::from(InsertionOutcome::DriverFailure), 0x81);
    assert_eq!(u32::from(ShutdownOutcome::Unsupported), 0x83);
    assert_eq!(u32::from(StatusEvent::Insertion), 0x200);
    assert_eq!(u32::from(StatusEvent::Shutdown), 0x100);
    let missing = MissingResources {
        lacks_interrupts: true,
        ..MissingResources::default()
    };
    assert_eq!(
        InsertionOutcome::from(missing),
        InsertionOutcome::Unknown(0x94)
    );
}

#[test]
fn every_name_has_its_code() {
    codes! {
        StatusEvent: u32 {
            BusCheck = 0x00,
            DeviceCheck = 0x01,
            EjectionRequest = 0x03,
            DisconnectRecovery = 0x0F,
            Shutdown = 0x0100,
            Ejection = 0x0103,
            Insertion = 0x0200,
            Unidentified = 0xFFFF_FFFF,
        }
        EjectionOutcome: u32 {
            Success = 0x00,
            Failure = 0x01,
            UnrecognizedEvent = 0x02,
            Unsupported = 0x80,
            UsedByApplication = 0x81,
            Busy = 0x82,
            BusyDependency = 0x83,
            InProgress = 0x84,
        }
        InsertionOutcome: u32 {
            Success = 0x00,
            Failure = 0x01,
            UnrecognizedEvent = 0x02,
            InProgress = 0x80,
            DriverFailure = 0x81,
            Unsupported = 0x82,
        }
        ShutdownOutcome: u32 {
            Success = 0x00,
            Failure = 0x01,
            UnrecognizedEvent = 0x02,
            Denied = 0x80,
            InProgress = 0x81,
            Completed = 0x82,
            Unsupported = 0x83,
        }
        RecoveryOutcome: u16 {
            Success = 0x00,
            Failure = 0x01,
            UnrecognizedEvent = 0x02,
            Recovered = 0x80,
            Unrecovered = 0x81,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        MissingResources {
            lacks_memory = 0,
            lacks_ports = 1,
            lacks_interrupts = 2,
            lacks_buses = 3,
        }
        RecoveryStatus {
            outcome = 0..=15,
            port = 16..=31,
        }
    }
}
