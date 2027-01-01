// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Thermal zones: the temperatures that call for action and the devices that carry it out.

use crate::device::thermal::relation::{ACTIVE_LEVELS, ActiveRelations, ThermalRelation};
use crate::device::thermal::temperature::Temperature;
use crate::foundation::bits::{choice, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::name::Segment;
use crate::machine::host::Host;
use crate::machine::query::interface;
use crate::machine::sequence::Sequence;
use crate::machine::shape::Named;
use crate::machine::state::Machine;

enumeration! {
    pub enum ThermalNotification: u64 {
        TemperatureChange = 0x80,
        TripPointChange = 0x81,
        DeviceListChange = 0x82,
        RelationshipChange = 0x83,
    }
}

const WHOLE_PERCENT: u32 = 100;
const MILLISECONDS_PER_TENTH: u32 = 100;

choice! {
    pub enum CoolingMode {
        Active,
        Passive,
    }
}

interface! {
    pub struct ThermalZone {
        temperature() -> Option<Temperature> = b"_TMP",
        has_relative_temperatures() -> bool = b"_RTV",
        critical_temperature() -> Temperature = b"_CRT",
        hot_temperature() -> Temperature = b"_HOT",
        standby_temperature() -> Temperature = b"_CR3",
        passive_temperature() -> Temperature = b"_PSV",
        passive_devices<'machine>() -> Sequence<'machine, Named<'machine>> = b"_PSL",
        first_passive_constant() -> u32 = b"_TC1",
        second_passive_constant() -> u32 = b"_TC2",
        sampling_tenths_of_seconds() -> u32 = b"_TSP",
        sampling_milliseconds() -> u32 = b"_TFP",
        polling_tenths_of_seconds() -> u32 = b"_TZP",
        minimum_throttle_percent() -> u32 = b"_MTL",
        members<'machine>() -> Sequence<'machine, Named<'machine>> = b"_TZD",
        sensor<'machine>() -> Named<'machine> = b"_TSN",
        relations<'machine>() -> Sequence<'machine, ThermalRelation<'machine>> = b"_TRT",
        active_relations<'machine>() -> ActiveRelations<'machine> = b"_ART",
        set_cooling(mode: CoolingMode, noise_limit: u32, power_limit: u32) = b"_SCP",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PassiveCooling {
    pub target: Temperature,
    pub first_constant: u32,
    pub second_constant: u32,
    pub minimum_percent: u32,
    pub sampling_milliseconds: Option<u32>,
}

impl PassiveCooling {
    #[must_use]
    pub fn next_performance(
        &self,
        percent: u32,
        previous: Temperature,
        current: Temperature,
    ) -> u32 {
        let [previous, current, target] = [previous, current, self.target]
            .map(|temperature| i64::from(temperature.tenths_of_kelvin()));
        let trend = current
            .saturating_sub(previous)
            .saturating_mul(self.first_constant.into());
        let excess = current
            .saturating_sub(target)
            .saturating_mul(self.second_constant.into());
        let reduction = trend.saturating_add(excess);
        let performance = i64::from(percent).saturating_sub(reduction).max(0);
        u32::try_from(performance)
            .unwrap_or(u32::MAX)
            .max(self.minimum_percent)
            .min(WHOLE_PERCENT)
    }
}

impl ThermalZone {
    pub fn passive_cooling(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
    ) -> Result<Option<PassiveCooling>> {
        let target = self.passive_temperature(machine, host)?;
        let first = self.first_passive_constant(machine, host)?;
        let second = self.second_passive_constant(machine, host)?;
        let (Some(target), Some(first_constant), Some(second_constant)) = (target, first, second)
        else {
            return Ok(None);
        };
        let minimum = self.minimum_throttle_percent(machine, host)?;
        let mut sampling_milliseconds = self.sampling_milliseconds(machine, host)?;
        if sampling_milliseconds.is_none() {
            let tenths = self.sampling_tenths_of_seconds(machine, host)?;
            sampling_milliseconds =
                tenths.map(|tenths| tenths.saturating_mul(MILLISECONDS_PER_TENTH));
        }
        Ok(Some(PassiveCooling {
            target,
            first_constant,
            second_constant,
            minimum_percent: minimum.unwrap_or_default(),
            sampling_milliseconds,
        }))
    }

    pub fn active_temperature(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        level: u8,
    ) -> Result<Option<Temperature>> {
        machine.query(host, self.node(), name_level(b'C', level)?, &[])
    }

    pub fn active_devices<'machine>(
        self,
        machine: &'machine mut Machine<'_>,
        host: &mut dyn Host,
        level: u8,
    ) -> Result<Option<Sequence<'machine, Named<'machine>>>> {
        machine.query(host, self.node(), name_level(b'L', level)?, &[])
    }
}

fn name_level(kind: u8, level: u8) -> Result<Segment> {
    if usize::from(level) >= ACTIVE_LEVELS {
        return Err(Error::ValueOutOfRange);
    }
    Segment::from_bytes([b'_', b'A', kind, b'0'.saturating_add(level)])
}
