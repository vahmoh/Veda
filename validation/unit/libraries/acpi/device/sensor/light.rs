// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of ambient light sensors: readings, the response curve and polling.

use acpi::bytecode::assembly::Package;
use acpi::device::sensor::light::{
    Chromaticity, LightNotification, LightReading, LightResponse, LightSensor,
};
use acpi::foundation::error::Error;
use acpi::foundation::writer::Writer;
use acpi::machine::sequence::Sequence;
use acpi::machine::shape::Shape;

use crate::{answers, codes, declares, name, positions};

#[test]
fn light_has_brightness_and_color() {
    let response = |brightness_percent, illuminance_lux| LightResponse {
        brightness_percent,
        illuminance_lux,
    };
    let responses = [response(70, 0), response(100, 300), response(150, 1_000)];
    let curve = (
        Package((70_u8, 0_u8)),
        Package((100_u8, 300_u16)),
        Package((150_u8, 1_000_u16)),
    );
    answers! {
        LightSensor,
        (
            name("_ALI", 300_u16),
            name("_ALT", 6_500_u16),
            name("_ALC", 0x0C37_0CDA_u32),
            name("_ALR", Package(curve)),
            name("_ALP", 100_u8),
        ),
        illuminance_lux() => LightReading::Measured(300),
        color_temperature_kelvins() => LightReading::Measured(6_500),
        chromaticity() => LightReading::Measured(Chromaticity {
            y_ten_thousandths: 3_290,
            x_ten_thousandths: 3_127,
        }),
        responses() => Sequence::new(&responses),
        polling_tenths_of_seconds() => 100,
    }
    declares! {
        LightResponse: responses[1],
    }
}

#[test]
fn readings_can_leave_the_range() {
    for above in [u64::MAX, u32::MAX.into()] {
        answers! {
            LightSensor,
            (name("_ALI", above), name("_ALT", above), name("_ALC", above)),
            illuminance_lux() => LightReading::AboveRange,
            color_temperature_kelvins() => LightReading::AboveRange,
            chromaticity() => LightReading::AboveRange,
        }
    }
    answers! {
        LightSensor,
        (name("_ALI", 0_u8), name("_ALT", 0_u8), name("_ALC", 0_u8)),
        illuminance_lux() => LightReading::BelowRange,
        color_temperature_kelvins() => LightReading::BelowRange,
        chromaticity() => LightReading::BelowRange,
    }
    answers! {
        LightSensor,
        (name("_ALI", 1_u8), name("_ALT", u32::MAX - 1)),
        illuminance_lux() => LightReading::Measured(1),
        color_temperature_kelvins() => LightReading::Measured(u32::MAX - 1),
    }
    declares! {
        LightReading<u32>: LightReading::BelowRange => 0_u8,
        LightReading<u32>: LightReading::Measured(300) => 300_u16,
        LightReading<u32>: LightReading::AboveRange => u64::MAX,
        LightReading<u32>: LightReading::Measured(u32::MAX - 1) => u32::MAX - 1,
    }
    for value in [0, u32::MAX] {
        let mut writer = Writer::measuring();
        let outcome = LightReading::Measured(value).declare(&mut writer);
        assert_eq!(outcome, Err(Error::ValueOutOfRange));
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        LightNotification: u64 {
            IlluminanceChange = 0x80,
            ColorChange = 0x81,
            ResponseChange = 0x82,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        Chromaticity {
            y_ten_thousandths = 0..=15,
            x_ten_thousandths = 16..=31,
        }
    }
}
