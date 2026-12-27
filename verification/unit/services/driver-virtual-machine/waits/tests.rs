// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `driver_virtual_machine::waits`.

use alloc::vec;

use super::*;
use abi::signals;

fn wait(key: u64, items: usize) -> Wait {
    let item = WaitItem { handle: 7, signals: signals::READABLE, ..WaitItem::default() };
    Wait::new(key, 0x1000, vec![item; items], 1000)
}

#[test]
fn the_waits_that_go_on_fit_one_wait_of_the_kernels_with_the_waiters_event() {
    let mut p = Pending::default();
    p.admit(wait(1, 1000), 0).unwrap();
    assert_eq!(p.admit(wait(2, 24), 0), Err(Error::LimitReached));
    p.admit(wait(3, 23), 0).unwrap();
    assert_eq!(p.items + 1, abi::WAIT_MANY_MAX);
    assert_eq!(p.admit(wait(4, 1), 0), Err(Error::LimitReached));
    // A wait of as many items as the kernel takes does not go on: the
    // waiter's event is one more.
    assert!(p.cancel(1));
    assert!(!p.cancel(1));
    assert_eq!(p.admit(wait(5, abi::WAIT_MANY_MAX), 0), Err(Error::LimitReached));
    p.admit(wait(6, 1000), 0).unwrap();
    // Settled: what goes on comes back with its items.
    let all = p.take();
    assert_eq!((all.len(), p.items), (2, 0));
    assert_ne!(all[0].id(), all[1].id());
    for w in all {
        p.restore(w);
    }
    assert_eq!(p.items, 1023);
}

#[test]
fn the_waits_that_go_on_and_those_not_in_the_ring_yet_fit_the_ring() {
    let mut p = Pending::default();
    for key in 0..MAX_WAITS as u64 - 10 {
        p.admit(wait(key, 1), 10).unwrap();
    }
    assert_eq!(p.admit(wait(999, 1), 10), Err(Error::LimitReached));
    assert_eq!(p.len(), MAX_WAITS - 10);
}

#[test]
fn a_wait_names_its_handles() {
    let mut p = Pending::default();
    p.admit(wait(1, 2), 0).unwrap();
    assert!(p.names(7));
    assert!(!p.names(8));
    assert!(p.names_any(&[8, 7]));
    assert!(!p.names_any(&[]));
    p.cancel(1);
    assert!(!p.names(7));
}

#[test]
fn a_wait_finishes_when_a_signal_comes_or_its_deadline_passes() {
    let mut w = wait(1, 2);
    let nothing = w.items.clone();
    assert!(w.outcome(Round::Missed, &[], 5000).is_none());
    assert!(w.outcome(Round::Waited, &nothing, 999).is_none());
    // A signal: satisfied, what was observed in the guest's items.
    let mut seen = nothing.clone();
    seen[1].observed = signals::READABLE | signals::WRITABLE;
    seen[0].observed = signals::WRITABLE;
    let done = w.outcome(Round::Waited, &seen, 10).unwrap();
    assert_eq!((done.key, done.status, done.satisfied), (1, b::OK, 1));
    assert_eq!(w.items[0].observed, signals::WRITABLE);
    // The deadline.
    let mut w = wait(2, 1);
    let done = w.outcome(Round::Waited, &w.items.clone(), 1000).unwrap();
    assert_eq!((done.status, done.satisfied), (Error::TimedOut as u32, 0));
    // A handle gone.
    let done = wait(3, 1).outcome(Round::Failed(Error::BadHandle), &[], 0).unwrap();
    assert_eq!(done.status, Error::BadHandle as u32);
}

#[test]
fn an_items_address_is_checked() {
    assert_eq!(observed_at(0x1000, 2), Some(0x1000 + 2 * 16 + 8));
    assert_eq!(observed_at(u64::MAX - 8, 0), Some(u64::MAX));
    assert_eq!(observed_at(u64::MAX - 7, 0), None);
    assert_eq!(observed_at(u64::MAX - 100, 10), None);
}
