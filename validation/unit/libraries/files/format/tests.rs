// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `files::format`.

use super::*;

#[test]
fn calendar_dates_and_days_agree() {
    use runtime::time::days_from_civil;
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    assert_eq!(days_from_civil(1969, 12, 31), -1);
    assert_eq!(days_from_civil(1600, 2, 29), -135_081);
    // Every day of four centuries, through leap days and the years that
    // skip them, there and back.
    for days in 0..146_097 * 4 {
        let d = DateTime::from_unix(days as u64 * 86_400);
        assert_eq!(days_from_civil(d.year, d.month, d.day), days, "{d:?}");
    }
}

#[test]
fn durations() {
    assert_eq!(duration(0), "0:00");
    assert_eq!(duration(8_999), "0:08");
    assert_eq!(duration(75_000), "1:15");
    assert_eq!(duration(3_599_999), "59:59");
    assert_eq!(duration(3_600_000), "1:00:00");
    assert_eq!(duration(36_610_000), "10:10:10");
}

#[test]
fn sizes() {
    assert_eq!(human_size(0), "0 B");
    assert_eq!(human_size(1023), "1023 B");
    assert_eq!(human_size(1024), "1.0 KiB");
    assert_eq!(human_size(1536), "1.5 KiB");
    assert_eq!(human_size(161_455), "157.7 KiB");
    // 1023.96 KiB rounds up into the next unit.
    assert_eq!(human_size(1_048_535), "1.0 MiB");
    assert_eq!(human_size(10 << 20), "10.0 MiB");
    assert_eq!(human_size((1 << 30) + (1 << 29)), "1.5 GiB");
    assert_eq!(human_size(u64::MAX), "16384.0 PiB");
}

#[test]
fn times() {
    const DAY: u64 = 86_400 * NS_PER_SEC;
    const HOUR: u64 = 3_600 * NS_PER_SEC;
    assert_eq!(format_time(0), "-");
    assert_eq!(format_time(DAY + HOUR + 5 * 60 * NS_PER_SEC), "1970-01-02 01:05");
    let t = 10 * DAY + 14 * HOUR + 5 * 60 * NS_PER_SEC;
    assert_eq!(friendly_time_at(0, t), "—");
    assert_eq!(friendly_time_at(t, t + HOUR), "Today, 14:05");
    assert_eq!(friendly_time_at(t, t + DAY), "Yesterday, 14:05");
    assert_eq!(friendly_time_at(t, t + 3 * DAY), "11 Jan 1970, 14:05");
}
