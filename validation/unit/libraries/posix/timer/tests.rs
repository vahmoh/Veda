// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::timer`.

use super::*;

fn timer() -> Timer {
    Timer { clock: Clock::Monotonic, realtime: false, deadline: None, interval: 0, notify: Notify::Nothing, overrun: 0 }
}

#[test]
fn a_periodic_timer_counts_every_expiration_it_missed() {
    let mut t = timer();
    t.set(1000, 500, 100, false, 0);
    assert_eq!(t.expire(1499), 0);
    assert_eq!(t.expire(1500), 1);
    assert_eq!(t.deadline, Some(1600));
    // Late by 3.5 periods: 4 expirations, the next on the period.
    assert_eq!(t.expire(1950), 4);
    assert_eq!(t.deadline, Some(2000));
    assert_eq!(t.left(1950), (50, 100));
}

#[test]
fn a_timer_that_expires_once_is_disarmed_after() {
    let mut t = timer();
    t.set(0, 10, 0, false, 0);
    assert_eq!(t.expire(25), 1);
    assert_eq!((t.deadline, t.left(25)), (None, (0, 0)));
    // Absolute, and disarmed by a value of 0.
    t.set(100, 300, 0, true, 0);
    assert_eq!(t.deadline, Some(300));
    t.set(100, 0, 50, false, 0);
    assert_eq!((t.deadline, t.interval), (None, 50));
    // Absolute on the real-time clock: from now on the monotonic clock,
    // and at once for a time past.
    t.realtime = true;
    t.set(100, 5_000, 0, true, 4_000);
    assert_eq!(t.deadline, Some(1_100));
    t.set(100, 3_000, 0, true, 4_000);
    assert_eq!(t.deadline, Some(100));
}

#[test]
fn a_timer_about_to_expire_never_reads_as_disarmed() {
    let mut t = timer();
    t.set(0, 10, 0, false, 0);
    assert_eq!(t.left(10), (1, 0));
    assert_eq!(ns_timeval(1), Timeval { sec: 0, usec: 1 });
    assert_eq!(ns_timeval(1_500_000_001), Timeval { sec: 1, usec: 500_001 });
    assert_eq!(timeval_ns(Timeval { sec: 2, usec: 5 }), Ok(2_000_005_000));
    assert_eq!(timeval_ns(Timeval { sec: 0, usec: 1_000_000 }), Err(EINVAL));
}
