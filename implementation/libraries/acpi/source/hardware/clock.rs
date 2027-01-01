// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The battery-backed clock of the platform: the calendar it keeps and the alarm that ends a sleep.

use crate::foundation::decimal::CodedDecimal;
use crate::foundation::error::{Error, Result};
use crate::foundation::platform::{Location, MICROSECONDS_PER_MILLISECOND, Platform, Width, wait};
use crate::table::system::fixed::FixedDescription;

const SECOND: u8 = 0;
const SECOND_ALARM: u8 = 1;
const MINUTE: u8 = 2;
const MINUTE_ALARM: u8 = 3;
const HOUR: u8 = 4;
const HOUR_ALARM: u8 = 5;
const DAY: u8 = 7;
const MONTH: u8 = 8;
const YEAR: u8 = 9;
const PROGRESS: u8 = 10;
const CONTROL: u8 = 11;
const SIGNALS: u8 = 12;

const IS_UPDATING: u8 = 1 << 7;
const IS_STOPPED: u8 = 1 << 7;
const HAS_ALARM: u8 = 1 << 5;
const IS_BINARY: u8 = 1 << 2;
const COUNTS_EVERY_HOUR: u8 = 1 << 1;

const IS_AFTERNOON: u8 = 1 << 7;
const HOURS_PER_HALF: u8 = 12;
const FIRST_WILDCARD: u8 = 0xC0;
const ANY_TIME: u8 = 0xFF;
const ANY_DATE: u8 = 0;
const DAY_BITS: u8 = 0x3F;

const YEARS_PER_CENTURY: u16 = 100;
const CURRENT_CENTURY: u8 = 20;
const LEAP_YEAR: u16 = 2000;
const LONGEST_UPDATE: u64 = 100 * MICROSECONDS_PER_MILLISECOND;
const MOST_SAMPLES: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalendarTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl CalendarTime {
    fn validated(self) -> Result<Self> {
        let is_leap = if self.year.is_multiple_of(YEARS_PER_CENTURY) {
            self.year.is_multiple_of(400)
        } else {
            self.year.is_multiple_of(4)
        };
        let days = match self.month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if is_leap => 29,
            2 => 28,
            _ => 0,
        };
        let is_date = (1..=days).contains(&self.day);
        if is_date && self.hour < 24 && self.minute < 60 && self.second < 60 {
            Ok(self)
        } else {
            Err(Error::ValueOutOfRange)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WakeAlarm {
    pub month: Option<u8>,
    pub day: Option<u8>,
    pub hour: Option<u8>,
    pub minute: Option<u8>,
    pub second: Option<u8>,
}

impl WakeAlarm {
    fn validated(self) -> Result<Self> {
        let earliest = CalendarTime {
            year: LEAP_YEAR,
            month: self.month.unwrap_or(1),
            day: self.day.unwrap_or(1),
            hour: self.hour.unwrap_or_default(),
            minute: self.minute.unwrap_or_default(),
            second: self.second.unwrap_or_default(),
        };
        earliest.validated().map(|_| self)
    }
}

impl From<CalendarTime> for WakeAlarm {
    fn from(time: CalendarTime) -> Self {
        Self {
            month: Some(time.month),
            day: Some(time.day),
            hour: Some(time.hour),
            minute: Some(time.minute),
            second: Some(time.second),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Notation {
    control: u8,
}

impl Notation {
    const fn has(self, flag: u8) -> bool {
        self.control & flag != 0
    }

    fn pack(self, value: u8) -> Result<u8> {
        if self.has(IS_BINARY) {
            Ok(value)
        } else {
            CodedDecimal::new(value).map(CodedDecimal::to_bits)
        }
    }

    const fn unpack(self, bits: u8) -> Result<u8> {
        if self.has(IS_BINARY) {
            Ok(bits)
        } else {
            CodedDecimal::from_bits(bits).value()
        }
    }

    fn pack_hour(self, hour: u8) -> Result<u8> {
        if self.has(COUNTS_EVERY_HOUR) {
            return self.pack(hour);
        }
        let (half, hour) = hour
            .checked_sub(HOURS_PER_HALF)
            .map_or((0, hour), |hour| (IS_AFTERNOON, hour));
        let hour = if hour == 0 { HOURS_PER_HALF } else { hour };
        self.pack(hour).map(|bits| bits | half)
    }

    fn unpack_hour(self, bits: u8) -> Result<u8> {
        if self.has(COUNTS_EVERY_HOUR) {
            return self.unpack(bits);
        }
        let is_afternoon = bits & IS_AFTERNOON != 0;
        let first = if is_afternoon { HOURS_PER_HALF } else { 0 };
        match self.unpack(bits & !IS_AFTERNOON)? {
            HOURS_PER_HALF => Ok(first),
            hour @ 1..HOURS_PER_HALF => Ok(first.saturating_add(hour)),
            _ => Err(Error::ValueOutOfRange),
        }
    }

    fn unpack_date(self, bits: u8, last: u8) -> Option<u8> {
        let value = self.unpack(bits).ok();
        value.filter(|value| (1..=last).contains(value))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sample {
    registers: [u8; 6],
    century: Option<u8>,
    notation: Notation,
}

impl Sample {
    fn interpret(self) -> Result<CalendarTime> {
        let [second, minute, hour, day, month, year] = self.registers;
        let notation = self.notation;
        let year = u16::from(notation.unpack(year)?);
        if year >= YEARS_PER_CENTURY {
            return Err(Error::ValueOutOfRange);
        }
        let century = self.century.map(|century| notation.unpack(century));
        let century = u16::from(century.unwrap_or(Ok(CURRENT_CENTURY))?);
        let time = CalendarTime {
            year: century
                .saturating_mul(YEARS_PER_CENTURY)
                .saturating_add(year),
            month: notation.unpack(month)?,
            day: notation.unpack(day)?,
            hour: notation.unpack_hour(hour)?,
            minute: notation.unpack(minute)?,
            second: notation.unpack(second)?,
        };
        time.validated()
    }
}

type Setting = (Option<u8>, u8);

#[derive(Clone, Copy, Debug)]
pub struct RealTimeClock {
    day_alarm: Option<u8>,
    month_alarm: Option<u8>,
    century: Option<u8>,
}

impl RealTimeClock {
    pub fn new(description: &FixedDescription) -> Result<Self> {
        let description = description.effective();
        if description.boot.lacks_real_time_clock {
            return Err(Error::Unsupported);
        }
        let optional = |register| Some(register).filter(|register| *register > SIGNALS);
        let day_alarm = optional(description.day_alarm);
        Ok(Self {
            day_alarm,
            month_alarm: day_alarm.and_then(|_| optional(description.month_alarm)),
            century: optional(description.century),
        })
    }

    #[must_use]
    pub const fn has_day_alarm(&self) -> bool {
        self.day_alarm.is_some()
    }

    #[must_use]
    pub const fn has_month_alarm(&self) -> bool {
        self.month_alarm.is_some()
    }

    pub fn time(&self, platform: &mut dyn Platform) -> Result<CalendarTime> {
        let mut last = None;
        for _ in 0..MOST_SAMPLES {
            wait(platform, LONGEST_UPDATE, |platform| {
                read(platform, PROGRESS).map(|progress| progress & IS_UPDATING == 0)
            })?;
            let sample = self.sample(platform)?;
            if last == Some(sample) {
                return sample.interpret();
            }
            last = Some(sample);
        }
        Err(Error::TimeExhausted)
    }

    pub fn set_time(&self, platform: &mut dyn Platform, time: CalendarTime) -> Result<()> {
        let time = time.validated()?;
        let year = u8::try_from(time.year.wrapping_rem(YEARS_PER_CENTURY));
        let century = u8::try_from(time.year.wrapping_div(YEARS_PER_CENTURY));
        let (year, century) = (year.unwrap_or(u8::MAX), century.unwrap_or(u8::MAX));
        if self.century.is_none() && century != CURRENT_CENTURY {
            return Err(Error::ValueOutOfRange);
        }
        let control = read(platform, CONTROL)?;
        let notation = Notation { control };
        let settings = [
            (Some(SECOND), notation.pack(time.second)?),
            (Some(MINUTE), notation.pack(time.minute)?),
            (Some(HOUR), notation.pack_hour(time.hour)?),
            (Some(DAY), notation.pack(time.day)?),
            (Some(MONTH), notation.pack(time.month)?),
            (Some(YEAR), notation.pack(year)?),
            (self.century, notation.pack(century)?),
        ];
        write(platform, CONTROL, control | IS_STOPPED)?;
        let outcome = apply(platform, &settings);
        let restart = write(platform, CONTROL, control & !IS_STOPPED);
        outcome.and(restart)
    }

    pub fn alarm(&self, platform: &mut dyn Platform) -> Result<Option<WakeAlarm>> {
        let notation = Notation {
            control: read(platform, CONTROL)?,
        };
        if !notation.has(HAS_ALARM) {
            return Ok(None);
        }
        let [second, minute, hour] = [
            read(platform, SECOND_ALARM)?,
            read(platform, MINUTE_ALARM)?,
            read(platform, HOUR_ALARM)?,
        ]
        .map(|bits| Some(bits).filter(|bits| *bits < FIRST_WILDCARD));
        let mut read_date = |register: Option<u8>| {
            register.map_or(Ok(ANY_DATE), |register| read(platform, register))
        };
        let day = read_date(self.day_alarm)? & DAY_BITS;
        let month = read_date(self.month_alarm)?;
        let alarm = WakeAlarm {
            month: notation.unpack_date(month, 12),
            day: notation.unpack_date(day, 31),
            hour: hour.map(|bits| notation.unpack_hour(bits)).transpose()?,
            minute: minute.map(|bits| notation.unpack(bits)).transpose()?,
            second: second.map(|bits| notation.unpack(bits)).transpose()?,
        };
        alarm.validated().map(Some)
    }

    pub fn set_alarm(&self, platform: &mut dyn Platform, alarm: Option<WakeAlarm>) -> Result<()> {
        let control = read(platform, CONTROL)?;
        let settings = alarm.map(|alarm| self.arrange(Notation { control }, alarm));
        let settings = settings.transpose()?;
        write(platform, CONTROL, control & !HAS_ALARM)?;
        read(platform, SIGNALS)?;
        settings.map_or(Ok(()), |settings| {
            apply(platform, &settings)?;
            write(platform, CONTROL, control | HAS_ALARM)
        })
    }

    pub fn take_alarm(&self, platform: &mut dyn Platform) -> Result<bool> {
        read(platform, SIGNALS).map(|signals| signals & HAS_ALARM != 0)
    }

    fn sample(self, platform: &mut dyn Platform) -> Result<Sample> {
        let mut registers = [SECOND, MINUTE, HOUR, DAY, MONTH, YEAR];
        for register in &mut registers {
            *register = read(platform, *register)?;
        }
        let century = self.century.map(|register| read(platform, register));
        Ok(Sample {
            registers,
            century: century.transpose()?,
            notation: Notation {
                control: read(platform, CONTROL)?,
            },
        })
    }

    fn arrange(self, notation: Notation, alarm: WakeAlarm) -> Result<[Setting; 5]> {
        let alarm = alarm.validated()?;
        let lacks_day = alarm.day.is_some() && self.day_alarm.is_none();
        let lacks_month = alarm.month.is_some() && self.month_alarm.is_none();
        if lacks_day || lacks_month {
            return Err(Error::Unsupported);
        }
        let pack =
            |value: Option<u8>, wildcard| value.map_or(Ok(wildcard), |value| notation.pack(value));
        let hour = alarm.hour.map(|hour| notation.pack_hour(hour));
        Ok([
            (Some(SECOND_ALARM), pack(alarm.second, ANY_TIME)?),
            (Some(MINUTE_ALARM), pack(alarm.minute, ANY_TIME)?),
            (Some(HOUR_ALARM), hour.unwrap_or(Ok(ANY_TIME))?),
            (self.day_alarm, pack(alarm.day, ANY_DATE)?),
            (self.month_alarm, pack(alarm.month, ANY_DATE)?),
        ])
    }
}

fn locate(register: u8) -> Location {
    Location::RealTimeClockMemory {
        address: register.into(),
    }
}

fn read(platform: &mut dyn Platform, register: u8) -> Result<u8> {
    let value = platform.read(locate(register), Width::Byte)?;
    let [value, ..] = value.to_le_bytes();
    Ok(value)
}

fn write(platform: &mut dyn Platform, register: u8, value: u8) -> Result<()> {
    platform.write(locate(register), Width::Byte, value.into())
}

fn apply(platform: &mut dyn Platform, settings: &[Setting]) -> Result<()> {
    for (register, value) in settings {
        if let Some(register) = *register {
            write(platform, register, *value)?;
        }
    }
    Ok(())
}
