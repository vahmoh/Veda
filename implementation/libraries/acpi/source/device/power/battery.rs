// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Batteries: what they are, how full they are, their care and the power they can give.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::name::Segment;
use crate::foundation::text::Text;
use crate::machine::declaration::Declaration;
use crate::machine::host::Host;
use crate::machine::object::Object;
use crate::machine::query::interface;
use crate::machine::shape::package;
use crate::machine::state::Machine;

const SET_THRESHOLD: Segment = Segment::literal(*b"_BPT");
const THRESHOLD_REVISION: u32 = 1;
const WHOLE_PERCENT: u64 = 100;
const SECONDS_PER_HOUR: u64 = 3_600;

enumeration! {
    pub enum BatteryNotification: u64 {
        StatusChange = 0x80,
        InformationChange = 0x81,
        MaintenanceCheck = 0x82,
    }
}

enumeration! {
    pub enum PowerUnit: u32 {
        Milliwatts = 0,
        Milliamperes = 1,
    }
}

enumeration! {
    pub enum BatteryTechnology: u32 {
        Primary = 0,
        Secondary = 1,
    }
}

enumeration! {
    pub enum Swapping: u32 {
        Never = 0x00,
        Cold = 0x01,
        Hot = 0x10,
    }
}

impl Swapping {
    #[must_use]
    pub const fn works_while_running(self) -> bool {
        matches!(self, Self::Hot | Self::Unknown(2))
    }
}

package! {
    pub struct PlainBatteryInformation<'data> {
        unit: PowerUnit,
        design_capacity: Option<u32>,
        full_capacity: Option<u32>,
        technology: BatteryTechnology,
        design_millivolts: Option<u32>,
        warning_capacity: u32,
        low_capacity: u32,
        fine_granularity: u32,
        coarse_granularity: u32,
        model: Text<'data>,
        serial_number: Text<'data>,
        chemistry: Text<'data>,
        manufacturer: Text<'data>,
    }
}

package! {
    pub struct BatteryInformation<'data> {
        _: u32 = 1,
        unit: PowerUnit,
        design_capacity: Option<u32>,
        full_capacity: Option<u32>,
        technology: BatteryTechnology,
        design_millivolts: Option<u32>,
        warning_capacity: u32,
        low_capacity: u32,
        cycle_count: Option<u32>,
        accuracy_thousandths_percent: u32,
        maximum_sampling_milliseconds: Option<u32>,
        minimum_sampling_milliseconds: Option<u32>,
        maximum_averaging_milliseconds: Option<u32>,
        minimum_averaging_milliseconds: Option<u32>,
        fine_granularity: u32,
        coarse_granularity: u32,
        model: Text<'data>,
        serial_number: Text<'data>,
        chemistry: Text<'data>,
        manufacturer: Text<'data>,
        swapping: Swapping = Swapping::Never,
    }
}

bits! {
    pub struct BatteryState: u32 {
        is_discharging: bool = 0,
        is_charging: bool = 1,
        is_critical: bool = 2,
        is_charge_limited: bool = 3,
    }
}

package! {
    pub struct BatteryStatus {
        state: BatteryState,
        present_rate: Option<u32>,
        remaining_capacity: Option<u32>,
        present_millivolts: Option<u32>,
    }
}

impl BatteryStatus {
    #[must_use]
    pub fn remaining_percent(&self, full_capacity: Option<u32>) -> Option<u64> {
        scale(self.remaining_capacity, WHOLE_PERCENT, full_capacity)
    }

    #[must_use]
    pub fn remaining_seconds(&self) -> Option<u64> {
        let drain = self.present_rate.filter(|_| self.state.is_discharging);
        scale(self.remaining_capacity, SECONDS_PER_HOUR, drain)
    }
}

fn scale(value: Option<u32>, factor: u64, divisor: Option<u32>) -> Option<u64> {
    let scaled = u64::from(value?).saturating_mul(factor);
    scaled.checked_div(divisor?.into())
}

bits! {
    pub struct MaintenanceStatus: u32 {
        is_calibrating: bool = 0,
        is_charging_disabled: bool = 1,
        is_discharging_on_line_power: bool = 2,
        needs_calibration: bool = 3,
        needs_standby: bool = 4,
        is_limited_for_temperature: bool = 5,
        is_limited_for_protection: bool = 6,
    }
}

bits! {
    pub struct MaintenanceCapabilities: u32 {
        can_calibrate: bool = 0,
        can_disable_charging: bool = 1,
        can_discharge_on_line_power: bool = 2,
        affects_every_battery: bool = 3,
        charges_fully_first: bool = 4,
        can_suspend_limiting: bool = 5,
    }
}

package! {
    pub struct MaintenanceData {
        status: MaintenanceStatus,
        capabilities: MaintenanceCapabilities,
        calibration_cycles: Option<u32>,
        fast_calibration_seconds: Option<u32>,
        slow_calibration_seconds: Option<u32>,
    }
}

bits! {
    pub struct MaintenanceControl: u32 {
        calibrate: bool = 0,
        disable_charging: bool = 1,
        discharge_on_line_power: bool = 2,
        suspend_limiting: bool = 3,
    }
}

bits! {
    pub struct ThresholdSupport: u32 {
        has_instantaneous: bool = 0,
        has_sustainable: bool = 1,
    }
}

package! {
    pub struct PowerCharacteristics {
        _: u32 = 1,
        support: ThresholdSupport,
        maximum_instantaneous: Option<u32>,
        maximum_sustainable: Option<u32>,
    }
}

package! {
    pub struct PowerCapability {
        _: u32 = 1,
        instantaneous: Option<u32>,
        instantaneous_milliseconds: u32,
        sustainable: Option<u32>,
        sustainable_milliseconds: u32,
    }
}

enumeration! {
    pub enum ThresholdKind: u32 {
        ClearAll = 0,
        Instantaneous = 1,
        Sustainable = 2,
    }
}

enumeration! {
    pub enum ThresholdOutcome: u32 {
        Success = 0,
        InvalidValue = 1,
        Timeout = 2,
        HardwareError = 3,
        UnsupportedKind = 4,
        UnsupportedRevision = 5,
    }
}

enumeration! {
    pub enum MeasurementOutcome: u32 {
        Success = 0,
        OutOfRange = 1,
    }
}

interface! {
    pub struct Battery {
        information<'machine>() -> BatteryInformation<'machine> = b"_BIX",
        plain_information<'machine>() -> PlainBatteryInformation<'machine> = b"_BIF",
        status() -> BatteryStatus = b"_BST",
        set_trip_point(capacity: u32) = b"_BTP",
        set_level_thresholds(warning: u32, low: u32, wake: u32) = b"_BLT",
        set_thermal_limit(percent: u32) = b"_BTH",
        seconds_until_empty(rate: u32) -> Option<u32> = b"_BTM",
        seconds_until_charged(percent: u32) -> Option<u32> = b"_BCT",
        maintenance_data() -> MaintenanceData = b"_BMD",
        control_maintenance(control: MaintenanceControl) = b"_BMC",
        set_averaging_interval(milliseconds: u32) -> MeasurementOutcome = b"_BMA",
        set_sampling_time(milliseconds: u32) -> MeasurementOutcome = b"_BMS",
        power_characteristics() -> PowerCharacteristics = b"_BPC",
        power_capability() -> PowerCapability = b"_BPS",
    }
}

interface! {
    pub struct SmartBattery {
        managed_battery_count() -> u32 = b"_SBS",
    }
}

impl Battery {
    pub fn set_power_threshold(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        kind: ThresholdKind,
        value: u32,
    ) -> Result<Option<ThresholdOutcome>> {
        let settings =
            [THRESHOLD_REVISION, kind.into(), value].map(|setting| Object::Integer(setting.into()));
        let Some(method) = machine.child(self.node(), SET_THRESHOLD) else {
            return Ok(None);
        };
        let takes_package = matches!(
            machine.declaration(method),
            Ok(Declaration::Method(flags)) if flags.arguments == 1
        );
        let package: [Object<'_>; 1] = [settings.as_slice().into()];
        let arguments = if takes_package {
            package.as_slice()
        } else {
            settings.as_slice()
        };
        machine.query(host, self.node(), SET_THRESHOLD, arguments)
    }
}
