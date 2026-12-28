// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `media_decoder::schedule`.

extern crate std;

use super::*;
use alloc::vec::Vec;

#[test]
fn queues_count_and_bound_what_they_hold() {
    let mut q = PacketQueue::new(100);
    q.push(1, 60);
    assert!(!q.is_full());
    q.push(2, 60);
    assert!(q.is_full() && q.bytes() == 120 && q.len() == 2);
    assert_eq!(q.front(), Some(&1));
    assert_eq!(q.pop(), Some(1));
    assert!(!q.is_full() && q.bytes() == 60);
    let mut freed = Vec::new();
    q.push(3, 1);
    q.clear(|p| freed.push(p));
    assert_eq!(freed, [2, 3]);
    assert!(q.is_empty() && q.bytes() == 0);
    let mut many = PacketQueue::new(usize::MAX);
    for i in 0..MAX_PACKETS {
        many.push(i, 0);
    }
    assert!(many.is_full(), "too many small packets");
}

#[test]
fn reading_waits_for_a_full_queue() {
    // Video waits for input and has none: read.
    assert!(should_read(&[true, false], &[true, false], &[false, false]));
    // Nobody waits.
    assert!(!should_read(&[false, false], &[true, true], &[false, false]));
    // Sound waits, but the video queue is full: its decoder must take
    // some first.
    assert!(!should_read(&[false, true], &[false, true], &[true, false]));
    // A decoder that waits with packets queued is fed, not read for.
    assert!(!should_read(&[true, false], &[false, true], &[false, false]));
}
