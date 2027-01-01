// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of clocks: the exact time buffer, time zones, alarms and wake policies.

use acpi::Error;
use acpi::bytecode::assembly::Buffer;
use acpi::device::platform::clock::{
    AlarmStatus, AlarmTimer, Clock, ClockCapabilities, ClockOutcome, ClockTime, DaylightSaving,
    TimeZone,
};

use crate::{
    Laboratory, answers, assert_encoding, declares, locate, name, positions, recorded, recording,
    refuse,
};

const BYTES: [u8; 16] = [
    0xEA, 0x07, 12, 31, 23, 59, 58, 1, 0xE7, 0x03, 0xC4, 0xFF, 0x03, 0, 0, 0,
];

const TIME: ClockTime = ClockTime {
    year: 2026,
    month: 12,
    day: 31,
    hour: 23,
    minute: 59,
    second: 58,
    is_valid: true,
    milliseconds: 999,
    time_zone: TimeZone {
        minutes_from_universal: Some(-60),
    },
    daylight_saving: DaylightSaving {
        is_observed: true,
        is_in_effect: true,
    },
};

#[test]
fn clocks_tell_and_take_the_time() {
    answers! {
        Clock,
        (
            name("_GCP", 0x1FF_u16),
            name("_GRT", Buffer(&BYTES)),
            recording("_SRT", 1, 0_u8),
        ),
        capabilities() => ClockCapabilities {
            wakes_on_line_power: true,
            wakes_on_battery: true,
            has_time: true,
            has_milliseconds: true,
            has_wake_status: true,
            wakes_hibernation_on_line_power: true,
            wakes_soft_off_on_line_power: true,
            wakes_hibernation_on_battery: true,
            wakes_soft_off_on_battery: true,
        },
        time() => TIME,
        set_time(&TIME) => ClockOutcome::Success;
            "Buffer([EA, 07, 0C, 1F, 17, 3B, 3A, 01, E7, 03, C4, FF, 03, 00, 00, 00])",
        set_encoded_time(&[1, 2]) => ClockOutcome::Success; "Buffer([01, 02])",
    }
    declares! {
        ClockTime: TIME => Buffer(&BYTES),
    }
}

#[test]
fn clocks_have_alarms() {
    answers! {
        Clock,
        (
            recording("_GWS", 1, 3_u8),
            recording("_CWS", 1, 1_u8),
            recording("_TIV", 1, 0xFFFF_FFFF_u32),
            recording("_STV", 2, 0_u8),
            recording("_TIP", 1, 60_u8),
            recording("_STP", 2, 0_u8),
        ),
        alarm_status(AlarmTimer::Battery) => AlarmStatus {
            has_expired: true,
            has_woken: true,
        }; "0x1",
        clear_alarm_status(AlarmTimer::LinePower) => ClockOutcome::Failure; "0x0",
        alarm_seconds(AlarmTimer::LinePower) => None; "0x0",
        set_alarm(AlarmTimer::Battery, None) => ClockOutcome::Success; "0x1, 0xFFFFFFFF",
        late_wake_seconds(AlarmTimer::Battery) => Some(60); "0x1",
        set_late_wake(AlarmTimer::LinePower, Some(5)) => ClockOutcome::Success; "0x0, 0x5",
    }
}

#[test]
fn alarms_are_never_disabled_by_accident() {
    let mut laboratory = Laboratory::with_device(&recording("_STV", 2, 0_u8));
    let (mut machine, host) = laboratory.boot();
    let clock = Clock::new(locate(&machine, "DEV0"));
    let mut set = |seconds| {
        clock
            .set_alarm(&mut machine, host, AlarmTimer::Battery, seconds)
            .map(|_| recorded(&machine))
    };
    assert_eq!(set(Some(u32::MAX - 1)), Ok("0x1, 0xFFFFFFFE".to_owned()));
    assert_eq!(set(Some(u32::MAX)), Err(Error::ValueOutOfRange));
    assert_eq!(set(None), Ok("0x1, 0xFFFFFFFF".to_owned()));
}

#[test]
fn time_zones_are_bounded_or_unspecified() {
    let zone = |minutes_from_universal| TimeZone {
        minutes_from_universal,
    };
    assert_encoding(&zone(None), &[0xFF, 0x07]);
    assert_encoding(&zone(Some(1440)), &[0xA0, 0x05]);
    assert_encoding(&zone(Some(-1440)), &[0x60, 0xFA]);
    assert_eq!(refuse(&zone(Some(1441))), Error::ValueOutOfRange);
    assert_eq!(refuse(&zone(Some(i16::MIN))), Error::ValueOutOfRange);
    let time = ClockTime {
        time_zone: zone(Some(2047)),
        ..TIME
    };
    let mut laboratory = Laboratory::with_device(&recording("_SRT", 1, 0_u8));
    let (mut machine, host) = laboratory.boot();
    let clock = Clock::new(locate(&machine, "DEV0"));
    let outcome = clock.set_time(&mut machine, host, &time);
    assert_eq!(outcome, Err(Error::ValueOutOfRange));
    assert_eq!(recorded(&machine), "");
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ClockCapabilities {
            wakes_on_line_power = 0,
            wakes_on_battery = 1,
            has_time = 2,
            has_milliseconds = 3,
            has_wake_status = 4,
            wakes_hibernation_on_line_power = 5,
            wakes_soft_off_on_line_power = 6,
            wakes_hibernation_on_battery = 7,
            wakes_soft_off_on_battery = 8,
        }
        AlarmStatus {
            has_expired = 0,
            has_woken = 1,
        }
    }
}
