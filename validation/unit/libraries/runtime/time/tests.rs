// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `runtime::time`.

use super::*;

#[test]
fn month_names() {
    assert_eq!(month_name(1), "January");
    assert_eq!(month_name(9), "September");
    assert_eq!(month_name(12), "December");
    assert_eq!((month_name(0), month_name(13)), ("January", "December"));
    assert_eq!(DateTime::from_unix(0).month_name(), "January");
}

#[test]
fn months_have_their_days() {
    assert_eq!(days_in_month(2026, 1), 31);
    assert_eq!(days_in_month(2026, 4), 30);
    assert_eq!((days_in_month(2024, 2), days_in_month(2026, 2)), (29, 28));
    // Centuries are leap years only every fourth.
    assert_eq!((days_in_month(1900, 2), days_in_month(2000, 2)), (28, 29));
    assert_eq!(weekday(days_from_civil(2026, 10, 15)), 4);
    assert_eq!(weekday(-1), 3);
}

#[test]
fn dates_round_trip() {
    // 2026-10-15 12:34:56 UTC, a Thursday.
    let d = DateTime::from_unix(1_792_067_696);
    assert_eq!((d.year, d.month, d.day, d.hour, d.minute, d.second), (2026, 10, 15, 12, 34, 56));
    assert_eq!(d.weekday_name(), "Thursday");
    assert_eq!(days_from_civil(2026, 10, 15), 1_792_067_696 / 86_400);
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(days_from_civil(1969, 12, 31), -1);
}
