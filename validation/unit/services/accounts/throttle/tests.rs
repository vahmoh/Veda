// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `accounts::throttle`.

use super::*;

#[test]
fn the_first_wrong_passwords_cost_nothing_then_waits_grow() {
    let mut t = Throttle::new();
    let now = 1_000_000;
    for _ in 0..FREE {
        assert_eq!(t.failed(now), 0);
        assert_eq!(t.wait(now), 0);
    }
    let waits: std::vec::Vec<u64> = (0..6).map(|_| t.failed(now)).collect();
    assert_eq!(waits, [30, 60, 300, 900, 900, 900]);
    assert_eq!(t.wait(now), 900);
    assert_eq!(t.wait(now + 899), 1);
    assert_eq!(t.wait(now + 900), 0);
    assert_eq!(t.failures(), FREE + 6);
    // The right password: the count starts again.
    t.succeeded();
    assert_eq!((t.failures(), t.wait(now)), (0, 0));
    assert_eq!(t.failed(now), 0);
}

#[test]
fn the_count_outlives_a_restart() {
    let mut t = Throttle::new();
    for _ in 0..=FREE {
        t.failed(500);
    }
    let back = Throttle::parse(&t.record(), 510);
    assert_eq!(back, t);
    assert_eq!(back.wait(510), 20);
    // The next wrong password waits longer, as it would have.
    let mut back = back;
    assert_eq!(back.failed(530), 60);
}

#[test]
fn records_read_back_are_checked() {
    let now = 10_000;
    // A clock put back does not make the wait longer than any there is.
    assert_eq!(Throttle::parse("9 99999999\n", now).wait(now), MAX_WAIT_S);
    // A damaged record: the next wrong password waits.
    for damaged in ["", "x", "1", "1 2 3", "-1 5", "99999999999 5", "5 x"] {
        let mut t = Throttle::parse(damaged, now);
        assert_eq!((t.failures(), t.wait(now)), (FREE, 0), "{damaged:?}");
        assert_eq!(t.failed(now), 30, "{damaged:?}");
    }
    assert_eq!(Throttle::parse("0 0\n", now), Throttle::new());
}

#[test]
fn counts_and_times_do_not_overflow() {
    let mut t = Throttle { failures: u32::MAX, until: 0 };
    assert_eq!(t.failed(u64::MAX), MAX_WAIT_S);
    assert_eq!((t.failures(), t.wait(u64::MAX)), (u32::MAX, 0));
}

#[test]
fn each_account_counts_its_own() {
    let now = 1_000_000;
    let mut all = Throttles::new();
    for _ in 0..=FREE {
        all.of_mut(1001).failed(now);
    }
    assert_eq!(all.of(1001).wait(now), 30);
    // Another account signs in as before.
    assert_eq!((all.of(1000).failures(), all.of(1000).wait(now)), (0, 0));
    all.of_mut(1000).failed(now);
    // The record names those with wrong passwords, and is read back.
    assert_eq!(all.record(), std::format!("1000 1 {now}\n1001 5 {}\n", now + 30));
    let back = Throttles::parse(&all.record(), now + 10);
    assert_eq!(back.of(1001).wait(now + 10), 20);
    assert_eq!(back.of(1000).failures(), 1);
    // The right password, or an account removed, leaves it out.
    let mut back = back;
    back.of_mut(1000).succeeded();
    back.forget(1001);
    assert_eq!(back.record(), "");
    assert_eq!(Throttles::parse("", now), Throttles::new());
}

#[test]
fn a_damaged_record_makes_every_accounts_next_password_wait() {
    let now = 50_000;
    for damaged in
        ["x", "1000", "1000 1", "1000 1 2 3", "999 1 2", "60000 1 2", "1000 1 2\n1000 3 4", "* 1 2\n* 1 2", "1001 x 5"]
    {
        let mut t = Throttles::parse(damaged, now);
        assert_eq!(t.of(1000).failures(), FREE, "{damaged:?}");
        assert_eq!(t.of_mut(1234).failed(now), 30, "{damaged:?}");
        // ... and it says so when written back, for those it does not
        // name.
        assert!(t.record().starts_with("* "), "{damaged:?}");
        let again = Throttles::parse(&t.record(), now);
        assert_eq!(again.of(1500).failures(), FREE, "{damaged:?}");
    }
    // A record of more accounts than there may be is damaged.
    let many: std::string::String = (0..=MAX_ACCOUNTS as u32 + 1).map(|i| std::format!("{} 1 0\n", 1000 + i)).collect();
    assert_eq!(Throttles::parse(&many, now).of(1000).failures(), FREE);
    // A record of the lock screen's from before accounts reads as the
    // first account's.
    assert_eq!(Throttle::parse("6 50030", now).wait(now), 30);
}
