// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of batteries: both information packages, status, maintenance and thresholds.

use acpi::Error;
use acpi::bytecode::assembly::{Package, Term};
use acpi::bytecode::token::Token;
use acpi::device::power::battery::{
    Battery, BatteryInformation, BatteryNotification, BatteryState, BatteryStatus,
    BatteryTechnology, MaintenanceCapabilities, MaintenanceControl, MaintenanceData,
    MaintenanceStatus, MeasurementOutcome, PlainBatteryInformation, PowerCapability,
    PowerCharacteristics, PowerUnit, SmartBattery, Swapping, ThresholdKind, ThresholdOutcome,
    ThresholdSupport,
};

use crate::{Laboratory, answers, codes, declares, locate, name, positions, recorded, recording};

const INFORMATION: BatteryInformation<'_> = BatteryInformation {
    unit: PowerUnit::Milliwatts,
    design_capacity: Some(50_000),
    full_capacity: Some(45_000),
    technology: BatteryTechnology::Secondary,
    design_millivolts: None,
    warning_capacity: 2_000,
    low_capacity: 1_000,
    cycle_count: Some(300),
    accuracy_thousandths_percent: 95_000,
    maximum_sampling_milliseconds: Some(1_000),
    minimum_sampling_milliseconds: Some(500),
    maximum_averaging_milliseconds: None,
    minimum_averaging_milliseconds: None,
    fine_granularity: 10,
    coarse_granularity: 25,
    model: acpi::foundation::text::Text::new(b"MODEL"),
    serial_number: acpi::foundation::text::Text::new(b"1234"),
    chemistry: acpi::foundation::text::Text::new(b"LiP"),
    manufacturer: acpi::foundation::text::Text::new(b"MAKER"),
    swapping: Swapping::Hot,
};

const PLAIN: PlainBatteryInformation<'_> = PlainBatteryInformation {
    unit: PowerUnit::Milliamperes,
    design_capacity: Some(5_000),
    full_capacity: None,
    technology: BatteryTechnology::Primary,
    design_millivolts: Some(11_100),
    warning_capacity: 250,
    low_capacity: 100,
    fine_granularity: 1,
    coarse_granularity: 1,
    model: INFORMATION.model,
    serial_number: INFORMATION.serial_number,
    chemistry: INFORMATION.chemistry,
    manufacturer: INFORMATION.manufacturer,
};

const STATUS: BatteryStatus = BatteryStatus {
    state: BatteryState {
        is_discharging: true,
        is_charging: false,
        is_critical: true,
        is_charge_limited: false,
    },
    present_rate: Some(12_000),
    remaining_capacity: Some(900),
    present_millivolts: None,
};

const MAINTENANCE: MaintenanceData = MaintenanceData {
    status: MaintenanceStatus {
        is_calibrating: false,
        is_charging_disabled: true,
        is_discharging_on_line_power: false,
        needs_calibration: true,
        needs_standby: false,
        is_limited_for_temperature: true,
        is_limited_for_protection: false,
    },
    capabilities: MaintenanceCapabilities {
        can_calibrate: true,
        can_disable_charging: false,
        can_discharge_on_line_power: true,
        affects_every_battery: false,
        charges_fully_first: true,
        can_suspend_limiting: false,
    },
    calibration_cycles: Some(40),
    fast_calibration_seconds: None,
    slow_calibration_seconds: Some(36_000),
};

#[test]
fn batteries_describe_themselves() {
    let status = (0x05_u8, 12_000_u16, 900_u16, 0xFFFF_FFFF_u32);
    answers! {
        Battery,
        (
            name("_BIX", INFORMATION),
            name("_BIF", PLAIN),
            name("_BST", Package(status)),
            name("_BMD", Package((0x2A_u8, 0x15_u8, 40_u8, 0xFFFF_FFFF_u32, 36_000_u16))),
        ),
        information() => INFORMATION,
        plain_information() => PLAIN,
        status() => STATUS,
        maintenance_data() => MAINTENANCE,
    }
    let numbers = [
        [1, 0, 50_000, 45_000, 1, u32::MAX, 2_000, 1_000],
        [300, 95_000, 1_000, 500, u32::MAX, u32::MAX, 10, 25],
    ];
    declares! {
        BatteryInformation<'_>: INFORMATION =>
            Package((numbers, "MODEL", "1234", "LiP", "MAKER", 0x10_u8)),
        PlainBatteryInformation<'_>: PLAIN,
        BatteryStatus: STATUS,
        MaintenanceData: MAINTENANCE,
    }
}

#[test]
fn gauges_follow_from_the_status() {
    let status = BatteryStatus {
        state: BatteryState {
            is_discharging: true,
            ..BatteryState::default()
        },
        present_rate: Some(12_000),
        remaining_capacity: Some(30_000),
        present_millivolts: None,
    };
    assert_eq!(status.remaining_percent(Some(45_000)), Some(66));
    assert_eq!(status.remaining_percent(Some(30_000)), Some(100));
    assert_eq!(status.remaining_seconds(), Some(9_000));
    let extreme = BatteryStatus {
        present_rate: Some(1),
        remaining_capacity: Some(u32::MAX),
        ..status
    };
    assert_eq!(extreme.remaining_percent(Some(1)), Some(429_496_729_500));
    assert_eq!(extreme.remaining_seconds(), Some(15_461_882_262_000));
    for full_capacity in [None, Some(0)] {
        assert_eq!(status.remaining_percent(full_capacity), None);
    }
    for silent in [
        BatteryStatus {
            present_rate: None,
            ..status
        },
        BatteryStatus {
            present_rate: Some(0),
            ..status
        },
        BatteryStatus {
            remaining_capacity: None,
            ..status
        },
        BatteryStatus {
            state: BatteryState::default(),
            ..status
        },
    ] {
        assert_eq!(silent.remaining_seconds(), None);
    }
}

#[test]
fn batteries_take_settings() {
    answers! {
        Battery,
        (
            recording("_BTP", 1, 0_u8),
            recording("_BLT", 3, 0_u8),
            recording("_BTH", 1, 0_u8),
            recording("_BTM", 1, 0xFFFF_FFFF_u32),
            recording("_BCT", 1, 3_600_u16),
            recording("_BMC", 1, 0_u8),
            recording("_BMA", 1, 1_u8),
            recording("_BMS", 1, 0_u8),
        ),
        set_trip_point(1_000) => (); "0x3E8",
        set_level_thresholds(3, 2, 1) => (); "0x3, 0x2, 0x1",
        set_thermal_limit(80) => (); "0x50",
        seconds_until_empty(0) => None; "0x0",
        seconds_until_charged(100) => Some(3_600); "0x64",
        control_maintenance(MaintenanceControl {
            calibrate: false,
            disable_charging: true,
            discharge_on_line_power: false,
            suspend_limiting: true,
        }) => (); "0xA",
        set_averaging_interval(250) => MeasurementOutcome::OutOfRange; "0xFA",
        set_sampling_time(500) => MeasurementOutcome::Success; "0x1F4",
    }
}

#[test]
fn batteries_have_peak_powers() {
    let characteristics = PowerCharacteristics {
        support: ThresholdSupport {
            has_instantaneous: true,
            has_sustainable: false,
        },
        maximum_instantaneous: Some(60_000),
        maximum_sustainable: None,
    };
    let capability = PowerCapability {
        instantaneous: Some(55_000),
        instantaneous_milliseconds: 10,
        sustainable: None,
        sustainable_milliseconds: 1_000,
    };
    answers! {
        Battery,
        (
            name("_BPC", Package((1_u8, 1_u8, 60_000_u16, 0xFFFF_FFFF_u32))),
            name("_BPS", Package((1_u8, 55_000_u16, 10_u8, 0xFFFF_FFFF_u32, 1_000_u16))),
        ),
        power_characteristics() => characteristics,
        power_capability() => capability,
    }
    declares! {
        PowerCharacteristics: characteristics => Package([1, 1, 60_000, u32::MAX]),
        PowerCapability: capability => Package([1, 55_000, 10, u32::MAX, 1_000]),
    }
}

fn threshold(objects: &impl Term) -> (Result<Option<ThresholdOutcome>, Error>, String) {
    let mut laboratory = Laboratory::with_device(objects);
    let (mut machine, host) = laboratory.boot();
    let battery = Battery::new(locate(&machine, "DEV0"));
    let kind = ThresholdKind::Sustainable;
    let outcome = battery.set_power_threshold(&mut machine, host, kind, 40_000);
    let recorded = recorded(&machine);
    (outcome, recorded)
}

#[test]
fn thresholds_follow_both_calling_conventions() {
    let success = Ok(Some(ThresholdOutcome::Success));
    let three = threshold(&recording("_BPT", 3, 0_u8));
    assert_eq!(three, (success, "0x1, 0x2, 0x9C40".into()));
    let one = threshold(&recording("_BPT", 1, 0_u8));
    assert_eq!(one, (success, "Package[0x1, 0x2, 0x9C40]".into()));
    let unsupported = threshold(&recording("_BPT", 3, 4_u8)).0;
    assert_eq!(unsupported, Ok(Some(ThresholdOutcome::UnsupportedKind)));
    let wrong = threshold(&recording("_BPT", 1, Token::Argument(0))).0;
    assert_eq!(wrong, Err(Error::UnexpectedType));
    assert_eq!(threshold(&()).0, Ok(None));
}

#[test]
fn swapping_has_two_spellings() {
    assert!(Swapping::Hot.works_while_running());
    assert!(Swapping::from(2).works_while_running());
    assert!(!Swapping::Cold.works_while_running());
    assert!(!Swapping::Never.works_while_running());
}

#[test]
fn smart_batteries_are_counted() {
    answers! {
        SmartBattery, name("_SBS", 4_u8),
        managed_battery_count() => 4,
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        BatteryNotification: u64 {
            StatusChange = 0x80,
            InformationChange = 0x81,
            MaintenanceCheck = 0x82,
        }
        PowerUnit: u32 {
            Milliwatts = 0,
            Milliamperes = 1,
        }
        BatteryTechnology: u32 {
            Primary = 0,
            Secondary = 1,
        }
        Swapping: u32 {
            Never = 0x00,
            Cold = 0x01,
            Hot = 0x10,
        }
        MeasurementOutcome: u32 {
            Success = 0,
            OutOfRange = 1,
        }
        ThresholdKind: u32 {
            ClearAll = 0,
            Instantaneous = 1,
            Sustainable = 2,
        }
        ThresholdOutcome: u32 {
            Success = 0,
            InvalidValue = 1,
            Timeout = 2,
            HardwareError = 3,
            UnsupportedKind = 4,
            UnsupportedRevision = 5,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        BatteryState {
            is_discharging = 0,
            is_charging = 1,
            is_critical = 2,
            is_charge_limited = 3,
        }
        MaintenanceStatus {
            is_calibrating = 0,
            is_charging_disabled = 1,
            is_discharging_on_line_power = 2,
            needs_calibration = 3,
            needs_standby = 4,
            is_limited_for_temperature = 5,
            is_limited_for_protection = 6,
        }
        MaintenanceCapabilities {
            can_calibrate = 0,
            can_disable_charging = 1,
            can_discharge_on_line_power = 2,
            affects_every_battery = 3,
            charges_fully_first = 4,
            can_suspend_limiting = 5,
        }
        MaintenanceControl {
            calibrate = 0,
            disable_charging = 1,
            discharge_on_line_power = 2,
            suspend_limiting = 3,
        }
        ThresholdSupport {
            has_instantaneous = 0,
            has_sustainable = 1,
        }
    }
}
