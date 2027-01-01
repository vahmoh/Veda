// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Power meters: measured consumption, trip points around it and the limits hardware enforces on it.

use crate::foundation::bits::{bits, choice, enumeration};
use crate::foundation::text::Text;
use crate::machine::query::interface;
use crate::machine::sequence::Sequence;
use crate::machine::shape::{Named, package};

enumeration! {
    pub enum PowerMeterNotification: u64 {
        CapabilityChange = 0x80,
        TripPointCrossed = 0x81,
        LimitChange = 0x82,
        LimitEnforced = 0x83,
        AveragingIntervalChange = 0x84,
    }
}

bits! {
    pub struct PowerMeterFeatures: u32 {
        can_measure: bool = 0,
        has_trip_points: bool = 1,
        has_hardware_limit: bool = 2,
        reports_enforcement: bool = 3,
        reports_battery_discharge: bool = 8,
    }
}

choice! {
    pub enum MeteredSide {
        Input,
        Output,
    }
}

enumeration! {
    pub enum MeterUnit: u32 {
        Milliwatts = 0,
    }
}

package! {
    pub struct PowerMeterCapabilities<'data> {
        features: PowerMeterFeatures,
        unit: MeterUnit,
        side: MeteredSide,
        accuracy_thousandths_percent: u32,
        sampling_milliseconds: Option<u32>,
        minimum_averaging_milliseconds: u32,
        maximum_averaging_milliseconds: u32,
        hysteresis: Option<u32>,
        has_configurable_limit: bool,
        minimum_limit: u32,
        maximum_limit: u32,
        model: Text<'data>,
        serial_number: Text<'data>,
        manufacturer: Text<'data>,
    }
}

enumeration! {
    pub enum MeterOutcome: u32 {
        Success = 0,
        OutOfRange = 1,
        Timeout = 2,
        Failure = 3,
    }
}

interface! {
    pub struct PowerMeter {
        capabilities<'machine>() -> PowerMeterCapabilities<'machine> = b"_PMC",
        measurement() -> Option<u32> = b"_PMM",
        set_trip_points(upper: u32, lower: u32) -> MeterOutcome = b"_PTP",
        averaging_milliseconds() -> Option<u32> = b"_GAI",
        set_averaging_interval(milliseconds: u32) -> MeterOutcome = b"_PAI",
        hardware_limit() -> Option<u32> = b"_GHL",
        set_hardware_limit(limit: u32) -> MeterOutcome = b"_SHL",
        metered_devices<'machine>() -> Sequence<'machine, Named<'machine>> = b"_PMD",
    }
}
