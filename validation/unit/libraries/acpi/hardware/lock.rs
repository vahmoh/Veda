// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the global lock, alone and under contention.

use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

use acpi::foundation::error::Error;
use acpi::hardware::lock::GlobalLock;

#[test]
fn a_free_lock_is_taken_and_returned() {
    let word = AtomicU32::new(0xABCD_0000);
    let lock = GlobalLock::new(&word);
    assert_eq!(lock.acquire(), Ok(()));
    assert_eq!(word.load(Ordering::Relaxed), 0xABCD_0002);
    assert!(!lock.release());
    assert_eq!(word.load(Ordering::Relaxed), 0xABCD_0000);
}

#[test]
fn a_taken_lock_remembers_who_waits() {
    let word = AtomicU32::new(2);
    let lock = GlobalLock::new(&word);
    assert_eq!(lock.acquire(), Err(Error::Pending));
    assert_eq!(word.load(Ordering::Relaxed), 3);
    assert_eq!(lock.acquire(), Err(Error::Pending));
    assert_eq!(word.load(Ordering::Relaxed), 3);
    assert!(lock.release());
    assert_eq!(word.load(Ordering::Relaxed), 0);
}

#[test]
fn a_stale_wish_is_forgotten_on_acquisition() {
    let word = AtomicU32::new(1);
    let lock = GlobalLock::new(&word);
    assert_eq!(lock.acquire(), Ok(()));
    assert_eq!(word.load(Ordering::Relaxed), 2);
}

#[test]
fn owners_exclude_each_other() {
    let word = AtomicU32::new(0);
    let (inside, entries) = (AtomicU32::new(0), AtomicU32::new(0));
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let lock = GlobalLock::new(&word);
                for _ in 0..500 {
                    while lock.acquire().is_err() {
                        thread::yield_now();
                    }
                    assert_eq!(inside.fetch_add(1, Ordering::SeqCst), 0);
                    entries.fetch_add(1, Ordering::Relaxed);
                    assert_eq!(inside.fetch_sub(1, Ordering::SeqCst), 1);
                    let _ = lock.release();
                }
            });
        }
    });
    assert_eq!(entries.load(Ordering::Relaxed), 2000);
    assert_eq!(word.load(Ordering::Relaxed) & 2, 0);
}
