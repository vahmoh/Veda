// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The time and alarm device: a clock, two timers and the wakes they cause.

use crate::foundation::bits::{bits, choice, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::foundation::writer::Writer;
use crate::machine::host::Host;
use crate::machine::query::interface;
use crate::machine::shape::buffers;
use crate::machine::state::Machine;

const TIME_LENGTH: usize = 16;

bits! {
    pub struct ClockCapabilities: u32 {
        wakes_on_line_power: bool = 0,
        wakes_on_battery: bool = 1,
        has_time: bool = 2,
        has_milliseconds: bool = 3,
        has_wake_status: bool = 4,
        wakes_hibernation_on_line_power: bool = 5,
        wakes_soft_off_on_line_power: bool = 6,
        wakes_hibernation_on_battery: bool = 7,
        wakes_soft_off_on_battery: bool = 8,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TimeZone {
    pub minutes_from_universal: Option<i16>,
}

impl TimeZone {
    const UNSPECIFIED: i16 = 2047;
    const LIMIT: i16 = 1440;
}

impl Layout<'_> for TimeZone {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let minutes = reader.read()?;
        Ok(Self {
            minutes_from_universal: Some(minutes).filter(|minutes| *minutes != Self::UNSPECIFIED),
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        let minutes = match self.minutes_from_universal {
            None => Self::UNSPECIFIED,
            Some(minutes) if minutes.unsigned_abs() <= Self::LIMIT.unsigned_abs() => minutes,
            Some(_) => return Err(Error::ValueOutOfRange),
        };
        writer.write(&minutes)
    }
}

bits! {
    pub struct DaylightSaving: u8 {
        is_observed: bool = 0,
        is_in_effect: bool = 1,
    }
}

record! {
    pub struct ClockTime {
        year: u16,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
        is_valid: bool,
        milliseconds: u16,
        time_zone: TimeZone,
        daylight_saving: DaylightSaving,
        _: 3,
    }
}

buffers!(ClockTime,);

enumeration! {
    pub enum AlarmTimer: u32 {
        LinePower = 0,
        Battery = 1,
    }
}

bits! {
    pub struct AlarmStatus: u32 {
        has_expired: bool = 0,
        has_woken: bool = 1,
    }
}

choice! {
    pub enum ClockOutcome {
        Success,
        Failure,
    }
}

interface! {
    pub struct Clock {
        capabilities() -> ClockCapabilities = b"_GCP",
        time() -> ClockTime = b"_GRT",
        set_encoded_time(time: &[u8]) -> ClockOutcome = b"_SRT",
        alarm_status(timer: AlarmTimer) -> AlarmStatus = b"_GWS",
        clear_alarm_status(timer: AlarmTimer) -> ClockOutcome = b"_CWS",
        alarm_seconds(timer: AlarmTimer) -> Option<u32> = b"_TIV",
        set_alarm(timer: AlarmTimer, seconds: Option<u32>) -> ClockOutcome = b"_STV",
        late_wake_seconds(timer: AlarmTimer) -> Option<u32> = b"_TIP",
        set_late_wake(timer: AlarmTimer, seconds: Option<u32>) -> ClockOutcome = b"_STP",
    }
}

impl Clock {
    pub fn set_time(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        time: &ClockTime,
    ) -> Result<Option<ClockOutcome>> {
        let mut memory = [0; TIME_LENGTH];
        let mut writer = Writer::new(&mut memory);
        writer.write(time)?;
        self.set_encoded_time(machine, host, writer.finish())
    }
}
