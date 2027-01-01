// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Temperature sensors inside devices: their thresholds, their zone and their readings.

use crate::device::thermal::temperature::Temperature;
use crate::machine::query::{Device, interface};
use crate::machine::shape::Named;

interface! {
    Device {
        thermal_zone<'machine>() -> Named<'machine> = b"_TZM",
        notification_threshold_tenths_of_kelvin() -> u32 = b"_NTT",
        trip_point_separation_tenths_of_kelvin() -> u32 = b"_TST",
        has_relative_temperatures() -> bool = b"_RTV",
        report_temperature(temperature: Temperature) = b"_DTI",
        report_trip_point(temperature: Temperature) = b"_TPT",
    }
}
