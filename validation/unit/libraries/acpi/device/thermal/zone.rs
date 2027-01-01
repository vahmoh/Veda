// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of thermal zones: every trip point, cooling devices by level and the cooling policy.

use acpi::Error;
use acpi::bytecode::assembly::Package;
use acpi::device::thermal::relation::ActiveRelations;
use acpi::device::thermal::temperature::Temperature;
use acpi::device::thermal::zone::{CoolingMode, PassiveCooling, ThermalNotification, ThermalZone};
use acpi::machine::sequence::Sequence;

use crate::{Laboratory, answers, codes, device, locate, name, path, recorded, recording};

#[test]
fn zones_have_trip_points() {
    let tenths = Temperature::from_tenths_of_kelvin;
    answers! {
        ThermalZone,
        (
            (
                name("_TMP", 3_032_u16),
                name("_RTV", 0_u8),
                name("_CRT", 3_782_u16),
                name("_HOT", 3_732_u16),
                name("_CR3", 3_700_u16),
                name("_PSV", 3_532_u16),
            ),
            (
                name("_TC1", 2_u8),
                name("_TC2", 5_u8),
                name("_TSP", 300_u16),
                name("_TFP", 250_u8),
                name("_TZP", 0_u8),
                name("_MTL", 25_u8),
            ),
            name("_AC0", 3_632_u16),
            recording("_SCP", 3, 0_u8),
        ),
        temperature() => Some(tenths(3_032)),
        has_relative_temperatures() => false,
        critical_temperature() => tenths(3_782),
        hot_temperature() => tenths(3_732),
        standby_temperature() => tenths(3_700),
        passive_temperature() => tenths(3_532),
        first_passive_constant() => 2,
        second_passive_constant() => 5,
        sampling_tenths_of_seconds() => 300,
        sampling_milliseconds() => 250,
        polling_tenths_of_seconds() => 0,
        minimum_throttle_percent() => 25,
        active_temperature(0) => tenths(3_632),
        set_cooling(CoolingMode::Passive, 3, 4) => (); "0x1, 0x3, 0x4",
    }
    let notification = ThermalNotification::from(0x83);
    assert_eq!(notification, ThermalNotification::RelationshipChange);
}

#[test]
fn passive_cooling_follows_trend_and_excess() {
    let tenths = Temperature::from_tenths_of_kelvin;
    let cooling = PassiveCooling {
        target: tenths(3_532),
        first_constant: 2,
        second_constant: 5,
        minimum_percent: 25,
        sampling_milliseconds: None,
    };
    for (percent, previous, current, expected) in [
        (100, 3_532, 3_532, 100),
        (100, 3_532, 3_533, 93),
        (93, 3_533, 3_533, 88),
        (88, 3_533, 3_532, 90),
        (80, 3_534, 3_530, 98),
        (90, 3_532, 3_522, 100),
        (30, 3_532, 3_533, 25),
        (10, 3_532, 3_532, 25),
        (400, 3_532, 3_532, 100),
        (100, 0, u32::MAX, 25),
        (0, u32::MAX, 0, 100),
    ] {
        let next = cooling.next_performance(percent, tenths(previous), tenths(current));
        assert_eq!(next, expected, "{percent} {previous} {current}");
    }
    let absurd = PassiveCooling {
        first_constant: u32::MAX,
        second_constant: u32::MAX,
        minimum_percent: 0,
        ..cooling
    };
    let hottest = tenths(u32::MAX);
    assert_eq!(absurd.next_performance(100, tenths(0), hottest), 0);
    assert_eq!(absurd.next_performance(0, hottest, tenths(0)), 100);
    let stubborn = PassiveCooling {
        minimum_percent: 101,
        ..cooling
    };
    assert_eq!(stubborn.next_performance(50, hottest, hottest), 100);
}

#[test]
fn zones_say_how_to_cool_passively() {
    let target = || name("_PSV", 3_532_u16);
    let first = || name("_TC1", 2_u8);
    let second = || name("_TC2", 5_u8);
    let complete = || (target(), first(), second());
    let expected = PassiveCooling {
        target: Temperature::from_tenths_of_kelvin(3_532),
        first_constant: 2,
        second_constant: 5,
        minimum_percent: 0,
        sampling_milliseconds: None,
    };
    let fast = PassiveCooling {
        minimum_percent: 25,
        sampling_milliseconds: Some(250),
        ..expected
    };
    let slow = PassiveCooling {
        sampling_milliseconds: Some(30_000),
        ..expected
    };
    let slowly = || name("_TSP", 300_u16);
    let fastest = (slowly(), name("_TFP", 250_u8), name("_MTL", 25_u8));
    let mut laboratory = Laboratory::new((
        device("PLN0", complete()),
        device("FST0", (complete(), fastest)),
        device("SLW0", (complete(), slowly())),
        device("NOT0", (first(), second())),
        device("NOT1", (target(), first())),
        device("NOT2", (target(), second())),
        device("ODD0", (name("_PSV", "hot"), first(), second())),
    ));
    let (mut machine, host) = laboratory.boot();
    for (path, expected) in [
        ("PLN0", Ok(Some(expected))),
        ("FST0", Ok(Some(fast))),
        ("SLW0", Ok(Some(slow))),
        ("NOT0", Ok(None)),
        ("NOT1", Ok(None)),
        ("NOT2", Ok(None)),
        ("ODD0", Err(Error::UnexpectedType)),
    ] {
        let zone = ThermalZone::new(locate(&machine, path));
        let cooling = zone.passive_cooling(&mut machine, host);
        assert_eq!(cooling, expected, "{path}");
    }
}

#[test]
fn zones_have_devices() {
    let path = path("\\DEV1");
    answers! {
        ThermalZone,
        (
            name("_PSL", Package((path,))),
            name("_TZD", Package((path, path))),
            name("_AL9", Package((path,))),
            name("_TRT", Package(())),
            name("_ART", Package((0_u8,))),
            recording("_TSN", 0, path),
        ),
        |device|
        sensor() => device,
        passive_devices() => Sequence::new(&[device]),
        members() => Sequence::new(&[device, device]),
        active_devices(9) => Sequence::new(&[device]),
        relations() => Sequence::default(),
        active_relations() => ActiveRelations {
            relations: Sequence::default(),
        },
    }
}

#[test]
fn unusual_zones_are_handled() {
    let mut laboratory = Laboratory::with_device(&recording("_SCP", 1, 0_u8));
    let (mut machine, host) = laboratory.boot();
    let zone = ThermalZone::new(locate(&machine, "DEV0"));
    let cooled = zone.set_cooling(&mut machine, host, CoolingMode::Active, 1, 1);
    assert_eq!(cooled, Ok(Some(())));
    assert_eq!(recorded(&machine), "0x0");
    let level = zone.active_temperature(&mut machine, host, 10);
    assert_eq!(level, Err(Error::ValueOutOfRange));
    let level = zone.active_devices(&mut machine, host, u8::MAX);
    assert_eq!(
        level.map(|devices| devices.is_some()),
        Err(Error::ValueOutOfRange)
    );
    let mut laboratory = Laboratory::with_device(&name("_TMP", 0xFFFF_FFFF_u32));
    let (mut machine, host) = laboratory.boot();
    let zone = ThermalZone::new(locate(&machine, "DEV0"));
    assert_eq!(zone.temperature(&mut machine, host), Ok(Some(None)));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        ThermalNotification: u64 {
            TemperatureChange = 0x80,
            TripPointChange = 0x81,
            DeviceListChange = 0x82,
            RelationshipChange = 0x83,
        }
    }
}
