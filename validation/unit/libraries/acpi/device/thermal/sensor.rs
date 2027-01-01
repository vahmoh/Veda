// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of temperature sensors: their zone, thresholds and reports to the firmware.

use acpi::device::Device;
use acpi::device::thermal::temperature::Temperature;

use crate::{answers, name, path, recording};

#[test]
fn devices_sense_temperatures() {
    let path = path("\\DEV1");
    let tenths = Temperature::from_tenths_of_kelvin;
    answers! {
        Device,
        (
            recording("_TZM", 0, path),
            name("_NTT", 5_u8),
            name("_TST", 10_u8),
            name("_RTV", 1_u8),
            recording("_DTI", 1, 0_u8),
            recording("_TPT", 1, 0_u8),
        ),
        |zone|
        thermal_zone() => zone,
        notification_threshold_tenths_of_kelvin() => 5,
        trip_point_separation_tenths_of_kelvin() => 10,
        has_relative_temperatures() => true,
        report_temperature(tenths(3_000)) => (); "0xBB8",
        report_trip_point(tenths(3_010)) => (); "0xBC2",
    }
}
