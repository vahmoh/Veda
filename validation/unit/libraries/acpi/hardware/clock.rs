// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the battery-backed clock: every notation, its alarm and clocks that misbehave.

use acpi::foundation::error::Error;
use acpi::foundation::platform::Location;
use acpi::hardware::clock::{CalendarTime, RealTimeClock, WakeAlarm};
use acpi::table::system::fixed::{BootFeatures, ExtendedBlocks, FixedDescription, FixedFeatures};

use crate::machine::host::{Gremlin, Simulator};

const DECIMAL_HALVES: u64 = 0x00;
const DECIMAL: u64 = 0x02;
const BINARY_HALVES: u64 = 0x04;
const BINARY: u64 = 0x06;

const PROGRESS: u64 = 0x0A;
const CONTROL: u64 = 0x0B;
const UNRELATED: u64 = 0x59;
const DAY_ALARM: u8 = 0x0D;
const MONTH_ALARM: u8 = 0x7F;
const CENTURY: u8 = 0x32;

const EVENING: CalendarTime = CalendarTime {
    year: 2026,
    month: 12,
    day: 31,
    hour: 23,
    minute: 58,
    second: 59,
};

const fn cell(address: u64) -> Location {
    Location::RealTimeClockMemory { address }
}

fn chip(registers: &[(u64, u64)]) -> Simulator {
    let mut host = Simulator {
        is_recording: true,
        ..Simulator::default()
    };
    for (address, value) in registers {
        *host.register(cell(*address)) = *value;
    }
    host
}

fn values(host: &mut Simulator, addresses: &[u64]) -> Vec<u64> {
    addresses
        .iter()
        .map(|address| *host.register(cell(*address)))
        .collect()
}

fn clock(day_alarm: u8, month_alarm: u8, century: u8) -> RealTimeClock {
    RealTimeClock::new(&FixedDescription {
        day_alarm,
        month_alarm,
        century,
        ..FixedDescription::default()
    })
    .unwrap()
}

fn complete_clock() -> RealTimeClock {
    clock(DAY_ALARM, MONTH_ALARM, CENTURY)
}

#[test]
fn time_is_understood_in_every_notation() {
    let decimal = [
        (0, 0x59),
        (2, 0x58),
        (7, 0x31),
        (8, 0x12),
        (9, 0x26),
        (0x32, 0x20),
    ];
    let binary = [(0, 59), (2, 58), (7, 31), (8, 12), (9, 26), (0x32, 20)];
    for (registers, control, hour) in [
        (decimal, DECIMAL, 0x23),
        (decimal, DECIMAL_HALVES, 0x91),
        (binary, BINARY, 23),
        (binary, BINARY_HALVES, 0x8B),
    ] {
        let control = control | UNRELATED;
        let mut host = chip(&registers);
        *host.register(cell(PROGRESS)) = 0x7F;
        *host.register(cell(CONTROL)) = control;
        *host.register(cell(4)) = hour;
        assert_eq!(complete_clock().time(&mut host), Ok(EVENING), "{control}");
        complete_clock().set_time(&mut host, EVENING).unwrap();
        assert_eq!(values(&mut host, &[4, CONTROL]), [hour, control]);
        let addresses = registers.map(|(address, _)| address);
        assert_eq!(
            values(&mut host, &addresses),
            registers.map(|(_, value)| value)
        );
    }
}

#[test]
fn every_hour_survives_the_trip() {
    for control in [DECIMAL_HALVES, DECIMAL, BINARY_HALVES, BINARY] {
        let mut seen = Vec::new();
        for hour in 0..24 {
            let mut host = chip(&[(CONTROL, control)]);
            let time = CalendarTime { hour, ..EVENING };
            complete_clock().set_time(&mut host, time).unwrap();
            assert_eq!(complete_clock().time(&mut host), Ok(time));
            complete_clock()
                .set_alarm(&mut host, Some(time.into()))
                .unwrap();
            assert_eq!(complete_clock().alarm(&mut host), Ok(Some(time.into())));
            seen.push(*host.register(cell(4)));
        }
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 24, "{control}");
    }
    let mut host = chip(&[(CONTROL, DECIMAL_HALVES)]);
    for (hour, bits) in [(0, 0x12), (1, 0x01), (11, 0x11), (12, 0x92), (13, 0x81)] {
        let time = CalendarTime { hour, ..EVENING };
        complete_clock().set_time(&mut host, time).unwrap();
        assert_eq!(values(&mut host, &[4]), [bits]);
    }
}

#[test]
fn the_calendar_knows_its_months() {
    let mut host = chip(&[(CONTROL, DECIMAL)]);
    let mut accepts = |year, month, day| {
        let time = CalendarTime {
            year,
            month,
            day,
            ..EVENING
        };
        let outcome = complete_clock().set_time(&mut host, time);
        assert!(matches!(outcome, Ok(()) | Err(Error::ValueOutOfRange)));
        outcome.is_ok()
    };
    let lengths = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    for (month, length) in (1..).zip(lengths) {
        assert!(accepts(2026, month, 1) && accepts(2026, month, length));
        assert!(!accepts(2026, month, 0) && !accepts(2026, month, length + 1));
    }
    assert!(!accepts(2026, 0, 1) && !accepts(2026, 13, 1));
    for (year, is_leap) in [(2024, true), (2000, true), (2100, false), (1900, false)] {
        assert_eq!(accepts(year, 2, 29), is_leap, "{year}");
    }
    assert!(accepts(9999, 12, 31) && !accepts(10_000, 1, 1));
    for time in [
        CalendarTime {
            hour: 24,
            ..EVENING
        },
        CalendarTime {
            minute: 60,
            ..EVENING
        },
        CalendarTime {
            second: 60,
            ..EVENING
        },
    ] {
        let outcome = complete_clock().set_time(&mut host, time);
        assert_eq!(outcome, Err(Error::ValueOutOfRange));
    }
}

#[test]
fn garbage_is_no_time() {
    let sound = [
        (0, 0x59),
        (2, 0x58),
        (4, 0x23),
        (7, 0x31),
        (8, 0x12),
        (9, 0x26),
        (CONTROL, DECIMAL),
        (0x32, 0x20),
    ];
    for (address, value) in [
        (0, 0x60),
        (0, 0x0A),
        (2, 0x60),
        (4, 0x24),
        (7, 0x32),
        (7, 0),
        (8, 0x13),
        (8, 0x0F),
        (9, 0xFF),
        (0x32, 0xA0),
        (CONTROL, BINARY),
        (CONTROL, DECIMAL_HALVES),
    ] {
        let mut host = chip(&sound);
        *host.register(cell(address)) = value;
        let outcome = complete_clock().time(&mut host);
        assert_eq!(outcome, Err(Error::ValueOutOfRange), "{address} {value}");
    }
    let binary = [(0, 1), (2, 2), (4, 3), (7, 4), (8, 5), (CONTROL, BINARY)];
    let mut host = chip(&binary);
    *host.register(cell(9)) = 100;
    let outcome = complete_clock().time(&mut host);
    assert_eq!(outcome, Err(Error::ValueOutOfRange));
}

#[test]
fn clocks_without_a_century_keep_the_current_one() {
    let mut host = chip(&[(CONTROL, DECIMAL)]);
    let clock = clock(0, 0, 0);
    clock.set_time(&mut host, EVENING).unwrap();
    assert_eq!(clock.time(&mut host), Ok(EVENING));
    for year in [1999, 2100] {
        let time = CalendarTime { year, ..EVENING };
        let outcome = clock.set_time(&mut host, time);
        assert_eq!(outcome, Err(Error::ValueOutOfRange));
        complete_clock().set_time(&mut host, time).unwrap();
        assert_eq!(complete_clock().time(&mut host), Ok(time));
    }
}

#[test]
fn the_clock_stands_still_while_it_is_set() {
    for (control, stopped, running) in [(0xE3, "0xE3", "0x63"), (0x42, "0xC2", "0x42")] {
        let mut host = chip(&[(CONTROL, control)]);
        complete_clock().set_time(&mut host, EVENING).unwrap();
        let written: Vec<_> = host
            .journal
            .iter()
            .filter(|entry| entry.starts_with("write"))
            .collect();
        let control = "write RealTimeClockMemory { address: 11 } Byte = ";
        assert_eq!(*written[0], format!("{control}{stopped}"));
        assert_eq!(*written[8], format!("{control}{running}"));
        assert_eq!(written.len(), 9);
    }
}

#[test]
fn updates_do_not_tear_the_time() {
    fn react(host: &mut Simulator, location: Location, written: Option<u64>) {
        if written.is_none() && location == cell(PROGRESS) {
            let progress = host.register(location);
            *progress = progress.saturating_sub(1);
        }
        if written.is_none() && location == cell(2) && *host.register(cell(0)) == 0x59 {
            *host.register(cell(0)) = 0;
            *host.register(cell(2)) = 0x59;
        }
    }
    let mut host = chip(&[
        (0, 0x59),
        (2, 0x58),
        (4, 0x23),
        (7, 0x31),
        (8, 0x12),
        (9, 0x26),
        (PROGRESS, 0x83),
        (CONTROL, DECIMAL),
        (0x32, 0x20),
    ]);
    host.react = Some(react);
    let time = CalendarTime {
        minute: 59,
        second: 0,
        ..EVENING
    };
    assert_eq!(complete_clock().time(&mut host), Ok(time));
}

#[test]
fn restless_clocks_are_given_up() {
    fn run_away(host: &mut Simulator, location: Location, written: Option<u64>) {
        if written.is_none() && location == cell(0) {
            *host.register(location) ^= 1;
        }
    }
    let mut host = chip(&[(CONTROL, DECIMAL)]);
    host.react = Some(run_away);
    let outcome = complete_clock().time(&mut host);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    let mut host = chip(&[(PROGRESS, 0x80)]);
    let outcome = complete_clock().time(&mut host);
    assert_eq!(outcome, Err(Error::TimeExhausted));
}

#[test]
fn alarms_may_leave_fields_open() {
    let mut host = chip(&[(CONTROL, DECIMAL | UNRELATED)]);
    let clock = complete_clock();
    assert_eq!(clock.alarm(&mut host), Ok(None));
    let addresses = [1, 3, 5, 0x0D, 0x7F, CONTROL];
    let hourly = WakeAlarm {
        minute: Some(30),
        second: Some(0),
        ..WakeAlarm::default()
    };
    clock.set_alarm(&mut host, Some(hourly)).unwrap();
    assert_eq!(
        values(&mut host, &addresses),
        [0, 0x30, 0xFF, 0, 0, DECIMAL | UNRELATED | 0x20]
    );
    assert_eq!(clock.alarm(&mut host), Ok(Some(hourly)));
    let yearly = WakeAlarm::from(EVENING);
    clock.set_alarm(&mut host, Some(yearly)).unwrap();
    assert_eq!(
        values(&mut host, &addresses),
        [0x59, 0x58, 0x23, 0x31, 0x12, DECIMAL | UNRELATED | 0x20]
    );
    *host.register(cell(0x0D)) |= 0xC0;
    *host.register(cell(0x7F)) = 0xFF;
    *host.register(cell(1)) = 0xC0;
    let open = WakeAlarm {
        month: None,
        second: None,
        ..yearly
    };
    assert_eq!(clock.alarm(&mut host), Ok(Some(open)));
    clock.set_alarm(&mut host, None).unwrap();
    assert_eq!(clock.alarm(&mut host), Ok(None));
    assert_eq!(values(&mut host, &[CONTROL]), [DECIMAL | UNRELATED]);
}

#[test]
fn alarms_ignore_dates_outside_of_the_calendar() {
    let clock = complete_clock();
    for (notation, day, month) in [(DECIMAL, 0x31, 0x12), (BINARY, 31, 12)] {
        let mut host = chip(&[(CONTROL, notation | 0x20)]);
        let mut read = |day, month| {
            *host.register(cell(0x0D)) = day;
            *host.register(cell(0x7F)) = month;
            let alarm = clock.alarm(&mut host).unwrap().unwrap();
            (alarm.day, alarm.month)
        };
        assert_eq!(read(day, month), (Some(31), Some(12)));
        assert_eq!(read(day + 1, month + 1), (None, None));
        assert_eq!(read(1, 1), (Some(1), Some(1)));
        assert_eq!(read(0, 0), (None, None));
    }
}

#[test]
fn alarms_change_only_while_they_are_off() {
    for [before, meanwhile, after] in [["0x63", "0x43", "0x63"], ["0x2", "0x2", "0x22"]] {
        let control = u64::from_str_radix(&before[2..], 16).unwrap();
        let mut host = chip(&[(CONTROL, control)]);
        complete_clock()
            .set_alarm(&mut host, Some(EVENING.into()))
            .unwrap();
        let prefix = "RealTimeClockMemory { address: ";
        let accesses: Vec<_> = host
            .journal
            .iter()
            .map(|entry| entry.replace(prefix, "").replace(" } Byte", ""))
            .collect();
        let expected = [
            &format!("read 11 = {before}"),
            &format!("write 11 = {meanwhile}"),
            "read 12 = 0x0",
            "write 1 = 0x59",
            "write 3 = 0x58",
            "write 5 = 0x23",
            "write 13 = 0x31",
            "write 127 = 0x12",
            &format!("write 11 = {after}"),
        ];
        assert_eq!(accesses, expected);
    }
}

#[test]
fn alarms_reach_as_far_as_the_clock_allows() {
    let mut host = chip(&[(CONTROL, DECIMAL)]);
    let daily = WakeAlarm {
        month: None,
        day: None,
        ..EVENING.into()
    };
    let monthly = WakeAlarm {
        day: Some(31),
        ..daily
    };
    let yearly = WakeAlarm::from(EVENING);
    for (clock, reach) in [
        (clock(0, 0, 0), 1),
        (clock(0, MONTH_ALARM, 0), 1),
        (clock(DAY_ALARM, 0, 0), 2),
        (complete_clock(), 3),
    ] {
        assert_eq!(clock.has_day_alarm(), reach > 1);
        assert_eq!(clock.has_month_alarm(), reach > 2);
        for (number, alarm) in (1..).zip([daily, monthly, yearly]) {
            let outcome = clock.set_alarm(&mut host, Some(alarm));
            let expected = if number <= reach {
                Ok(())
            } else {
                Err(Error::Unsupported)
            };
            assert_eq!(outcome, expected);
            if outcome.is_ok() {
                assert_eq!(clock.alarm(&mut host), Ok(Some(alarm)));
            }
        }
    }
}

#[test]
fn impossible_alarms_are_refused_untouched() {
    let mut host = chip(&[(CONTROL, 0x22)]);
    let accepted = WakeAlarm {
        month: Some(2),
        day: Some(29),
        ..WakeAlarm::default()
    };
    for alarm in [
        WakeAlarm {
            day: Some(30),
            ..accepted
        },
        WakeAlarm {
            day: Some(32),
            month: None,
            ..accepted
        },
        WakeAlarm {
            day: Some(0),
            ..accepted
        },
        WakeAlarm {
            month: Some(13),
            ..accepted
        },
        WakeAlarm {
            hour: Some(24),
            ..accepted
        },
        WakeAlarm {
            minute: Some(60),
            ..accepted
        },
        WakeAlarm {
            second: Some(60),
            ..accepted
        },
    ] {
        let outcome = complete_clock().set_alarm(&mut host, Some(alarm));
        assert_eq!(outcome, Err(Error::ValueOutOfRange));
    }
    assert!(host.journal.iter().all(|entry| entry.starts_with("read")));
    complete_clock()
        .set_alarm(&mut host, Some(accepted))
        .unwrap();
    assert_eq!(complete_clock().alarm(&mut host), Ok(Some(accepted)));
}

#[test]
fn garbage_is_no_alarm() {
    for (notation, address, value) in [
        (DECIMAL, 1, 0x5A),
        (DECIMAL, 1, 0x60),
        (DECIMAL, 3, 0xBF),
        (DECIMAL, 5, 0x1F),
        (DECIMAL, 5, 0x24),
        (DECIMAL, 0x0D, 0x30),
        (BINARY, 1, 60),
        (BINARY, 3, 75),
        (BINARY, 5, 24),
        (BINARY_HALVES, 5, 13),
    ] {
        let mut host = chip(&[(CONTROL, notation | 0x20), (0x7F, 2)]);
        *host.register(cell(5)) = 1;
        assert!(matches!(complete_clock().alarm(&mut host), Ok(Some(_))));
        *host.register(cell(address)) = value;
        let outcome = complete_clock().alarm(&mut host);
        assert_eq!(outcome, Err(Error::ValueOutOfRange), "{address} {value}");
    }
}

#[test]
fn a_ringing_alarm_is_taken_once() {
    fn react(host: &mut Simulator, location: Location, _: Option<u64>) {
        if location == cell(0x0C) {
            let signals = host.register(cell(0x40));
            let value = std::mem::take(signals);
            *host.register(location) = value;
        }
    }
    let mut host = chip(&[(0x40, 0xB0)]);
    host.react = Some(react);
    assert_eq!(complete_clock().take_alarm(&mut host), Ok(true));
    assert_eq!(complete_clock().take_alarm(&mut host), Ok(false));
    *host.register(cell(0x40)) = 0xDF;
    assert_eq!(complete_clock().take_alarm(&mut host), Ok(false));
}

#[test]
fn absent_clocks_are_unsupported() {
    let description = FixedDescription {
        boot: BootFeatures {
            lacks_real_time_clock: true,
            ..BootFeatures::default()
        },
        extended: Some(ExtendedBlocks::default()),
        ..FixedDescription::default()
    };
    let outcome = RealTimeClock::new(&description);
    assert_eq!(outcome.unwrap_err(), Error::Unsupported);
    let first = FixedDescription {
        extended: None,
        ..description
    };
    assert!(RealTimeClock::new(&first).is_ok());
}

#[test]
fn the_clock_itself_is_never_an_optional_register() {
    let mut host = chip(&[(CONTROL, DECIMAL)]);
    for register in 0..=0x0C {
        let clock = clock(register, register, register);
        assert!(!clock.has_day_alarm() && !clock.has_month_alarm());
        clock.set_time(&mut host, EVENING).unwrap();
        assert_eq!(clock.time(&mut host), Ok(EVENING));
    }
}

#[test]
fn reduced_hardware_names_no_optional_registers() {
    let clock = RealTimeClock::new(&FixedDescription {
        day_alarm: DAY_ALARM,
        month_alarm: MONTH_ALARM,
        century: CENTURY,
        features: FixedFeatures {
            is_hardware_reduced: true,
            ..FixedFeatures::default()
        },
        extended: Some(ExtendedBlocks::default()),
        ..FixedDescription::default()
    })
    .unwrap();
    assert!(!clock.has_day_alarm() && !clock.has_month_alarm());
    let mut host = chip(&[(CONTROL, DECIMAL), (CENTURY.into(), 0x19)]);
    clock.set_time(&mut host, EVENING).unwrap();
    assert_eq!(clock.time(&mut host), Ok(EVENING));
    assert_eq!(values(&mut host, &[CENTURY.into()]), [0x19]);
}

#[test]
fn failures_are_reported() {
    let mut host = chip(&[(CONTROL, DECIMAL)]);
    host.failure = Some(Error::DeviceFailure);
    let clock = complete_clock();
    assert_eq!(clock.time(&mut host), Err(Error::DeviceFailure));
    let outcome = clock.set_time(&mut host, EVENING);
    assert_eq!(outcome, Err(Error::DeviceFailure));
    assert_eq!(clock.alarm(&mut host), Err(Error::DeviceFailure));
    let outcome = clock.set_alarm(&mut host, None);
    assert_eq!(outcome, Err(Error::DeviceFailure));
    assert_eq!(clock.take_alarm(&mut host), Err(Error::DeviceFailure));
}

#[test]
fn gremlins_never_show_a_time_that_cannot_be_set() {
    let clock = complete_clock();
    let refusal = Err(Error::ValueOutOfRange);
    Gremlin::torment(|gremlin| {
        if let Ok(time) = clock.time(gremlin) {
            assert_ne!(clock.set_time(gremlin, time), refusal, "{time:?}");
        }
        if let Ok(alarm) = clock.alarm(gremlin) {
            assert_ne!(clock.set_alarm(gremlin, alarm), refusal, "{alarm:?}");
        }
        clock.take_alarm(gremlin).ok();
    });
}
