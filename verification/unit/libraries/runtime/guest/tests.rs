// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `runtime::guest`.

use core::sync::atomic::AtomicU32;
use std::thread;
use std::time::Duration;

use super::*;

#[test]
fn everyone_is_woken_at_once() {
    const WAITERS: usize = 4;
    static WORD: AtomicU32 = AtomicU32::new(0);
    let word = || WORD.as_ptr() as usize;
    let wake = |count| call(nr::FUTEX_WAKE, [word(), count, 0, 0, 0, 0]).unwrap().0;
    let waiters: [_; WAITERS] = core::array::from_fn(|_| {
        thread::spawn(move || {
            while WORD.load(Ordering::Acquire) == 0 {
                let _ = call(nr::FUTEX_WAIT, [word(), 0, abi::DEADLINE_INFINITE as usize, 0, 0, 0]);
            }
        })
    });
    // Those that are woken wait again: once all are asleep, one call
    // that wakes "everyone" (as `sync` says it) is to wake them all.
    let woken = (0..200)
        .map(|_| {
            thread::sleep(Duration::from_millis(5));
            wake(usize::MAX >> 1)
        })
        .find(|&woken| woken == WAITERS);
    WORD.store(1, Ordering::Release);
    while waiters.iter().any(|waiter| !waiter.is_finished()) {
        wake(1);
    }
    assert_eq!(woken, Some(WAITERS), "no call woke all of them");
}
