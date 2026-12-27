// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videos::output`.

use super::*;

const S: u64 = 1_000_000_000;

#[test]
fn tries_come_less_often_the_longer_the_service_is_away() {
    let mut r = Retry::new();
    assert!(r.due(0), "the first try is at once");
    r.failed(10 * S);
    assert!(!r.due(10 * S) && r.due(10 * S + Retry::FIRST_NS));
    let mut at = 10 * S;
    let mut waits = Vec::new();
    for _ in 0..8 {
        r.failed(at);
        waits.push(r.at() - at);
        at = r.at();
    }
    assert_eq!(waits[0], 2 * Retry::FIRST_NS);
    assert!(waits.windows(2).all(|w| w[1] >= w[0]));
    assert_eq!(*waits.last().unwrap(), Retry::MAX_NS, "no longer than the limit");
    // The service went (again): at once.
    r.reset();
    assert!(r.due(at));
    r.failed(u64::MAX - 1);
    assert_eq!(r.at(), u64::MAX);
}
