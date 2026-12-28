// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `alsa::player`.

use super::*;

#[test]
fn the_queue_deepens_with_underruns_and_recovers_without() {
    let mut depth = Depth::new();
    assert!(!depth.recover(10 * SHALLOWER_NS));
    // Underruns at 1 s, 2 s, ...: a period each, up to the most.
    for s in 1..=10 {
        depth.deepen(s * 1_000_000_000);
    }
    assert_eq!(depth.periods, MAX_DEPTH);
    // A while after the last one, a period less, and then a period less
    // for each while more, down to the usual depth.
    let last = 10 * 1_000_000_000;
    assert!(!depth.recover(last + SHALLOWER_NS - 1));
    assert!(depth.recover(last + SHALLOWER_NS));
    assert!(!depth.recover(last + SHALLOWER_NS + 1));
    let mut now = last + SHALLOWER_NS;
    while depth.recover(now + SHALLOWER_NS) {
        now += SHALLOWER_NS;
    }
    assert_eq!(depth.periods, DEPTH);
    assert_eq!(now, last + (MAX_DEPTH - DEPTH) as u64 * SHALLOWER_NS);
    // An underrun on the way back starts the wait again.
    depth.deepen(now);
    assert!(!depth.recover(now + SHALLOWER_NS / 2));
    assert_eq!(depth.periods, DEPTH + 1);
}

#[test]
fn all_that_the_card_was_given_is_counted() {
    const MS: u64 = 1_000_000;
    let mut heard = Heard::default();
    // Six periods of 10 ms, the last with half of it silence.
    (0..5).for_each(|_| heard.wrote(480, 480));
    heard.wrote(480, 240);
    assert!(!heard.until(6 * 480 - 100, 2 * MS));
    assert_eq!(heard.played, 0);
    // 25 ms on: two of them, the second 5 ms ago.
    assert!(heard.until(6 * 480 - 1_200, 25 * MS));
    assert_eq!((heard.played, heard.played_ns), (960, 20 * MS));
    // The card stops before the rest was seen to be heard.
    heard.over(100 * MS);
    assert_eq!((heard.played, heard.played_ns), (5 * 480 + 240, 100 * MS));
    // It starts again, and counts on from there.
    heard.wrote(480, 480);
    assert!(!heard.until(480, 110 * MS));
    assert!(heard.until(0, 120 * MS));
    assert_eq!((heard.played, heard.played_ns), (6 * 480 + 240, 120 * MS));
}
