// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of power meters: capabilities, measurements, trip points and limits.

use acpi::bytecode::assembly::Package;
use acpi::device::power::meter::{
    MeterOutcome, MeterUnit, MeteredSide, PowerMeter, PowerMeterCapabilities, PowerMeterFeatures,
    PowerMeterNotification,
};
use acpi::foundation::text::Text;
use acpi::machine::sequence::Sequence;

use crate::{answers, codes, declares, name, path, positions, recording};

const CAPABILITIES: PowerMeterCapabilities<'_> = PowerMeterCapabilities {
    features: PowerMeterFeatures {
        can_measure: true,
        has_trip_points: true,
        has_hardware_limit: false,
        reports_enforcement: false,
        reports_battery_discharge: true,
    },
    unit: MeterUnit::Milliwatts,
    side: MeteredSide::Output,
    accuracy_thousandths_percent: 99_000,
    sampling_milliseconds: None,
    minimum_averaging_milliseconds: 100,
    maximum_averaging_milliseconds: 60_000,
    hysteresis: Some(5),
    has_configurable_limit: true,
    minimum_limit: 10,
    maximum_limit: 20,
    model: Text::new(b"METER"),
    serial_number: Text::new(b""),
    manufacturer: Text::new(b"MAKER"),
};

#[test]
fn meters_measure_and_limit() {
    let path = path("\\DEV1");
    answers! {
        PowerMeter,
        (
            name("_PMC", CAPABILITIES),
            name("_PMM", 1_500_u16),
            recording("_PTP", 2, 0_u8),
            name("_GAI", 0xFFFF_FFFF_u32),
            recording("_PAI", 1, 2_u8),
            name("_GHL", 90_u8),
            recording("_SHL", 1, 3_u8),
            name("_PMD", Package((path,))),
        ),
        |device|
        capabilities() => CAPABILITIES,
        measurement() => Some(1_500),
        set_trip_points(2_000, 1_000) => MeterOutcome::Success; "0x7D0, 0x3E8",
        averaging_milliseconds() => None,
        set_averaging_interval(500) => MeterOutcome::Timeout; "0x1F4",
        hardware_limit() => Some(90),
        set_hardware_limit(80) => MeterOutcome::Failure; "0x50",
        metered_devices() => Sequence::new(&[device]),
    }
    declares! {
        PowerMeterCapabilities<'_>: CAPABILITIES,
    }
    assert_eq!(CAPABILITIES.features.to_bits(), Ok(0x103));
    let enforced = PowerMeterNotification::from(0x83);
    assert_eq!(enforced, PowerMeterNotification::LimitEnforced);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        PowerMeterNotification: u64 {
            CapabilityChange = 0x80,
            TripPointCrossed = 0x81,
            LimitChange = 0x82,
            LimitEnforced = 0x83,
            AveragingIntervalChange = 0x84,
        }
        MeterUnit: u32 {
            Milliwatts = 0,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        PowerMeterFeatures {
            can_measure = 0,
            has_trip_points = 1,
            has_hardware_limit = 2,
            reports_enforcement = 3,
            reports_battery_discharge = 8,
        }
    }
}
