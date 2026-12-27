// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `lock::idle`.

use super::*;

#[test]
fn until_a_time_is_chosen_it_follows_the_password() {
    assert_eq!(timeout(None, true), 300);
    assert_eq!(timeout(None, false), 0);
    // A time chosen holds, password or not: never, too.
    assert_eq!(timeout(Some(60), false), 60);
    assert_eq!(timeout(Some(0), true), 0);
    assert_eq!(timeout(Some(1800), true), 1800);
}

#[test]
fn only_the_times_offered_are_taken() {
    for s in IDLE_CHOICES_S {
        assert_eq!(acceptable(s), Ok(()));
    }
    for s in [1, 59, 61, 120, 299, 3600, u32::MAX] {
        assert_eq!(acceptable(s), Err(LockError::Invalid), "{s}");
    }
}

#[test]
fn a_choice_outlives_a_restart() {
    for s in IDLE_CHOICES_S {
        assert_eq!(parse(&record(s)), Some(s));
    }
    assert_eq!(record(900), "900\n");
}

#[test]
fn records_read_back_are_checked() {
    // Damaged, or a time not offered: as if none were chosen.
    for damaged in ["", "\n", "x", "-60", "60 300", "61\n", "99999999999", "0x3c", "1e3"] {
        assert_eq!(parse(damaged), None, "{damaged:?}");
    }
    assert_eq!(timeout(parse("7"), true), 300);
    assert_eq!(parse(" 1800 \n"), Some(1800));
}
