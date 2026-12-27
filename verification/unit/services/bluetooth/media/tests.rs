// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetoothd::media`.

use super::*;

const MS: u64 = 1_000_000;

#[test]
fn packets_go_at_the_rate_a_little_ahead() {
    let mut c = MediaClock::new(48_000, 0);
    // The lead's worth goes at once: three packets of 896 frames (56 ms,
    // the last of them due within the lead).
    let mut sent = 0;
    while c.due(0) {
        c.sent(896, 896, 0);
        sent += 1;
    }
    assert_eq!(sent, 3);
    // Then one each 18.67 ms.
    let next = c.next_ns();
    assert!(!c.due(next - 1));
    assert!(c.due(next));
    c.sent(896, 896, next);
    assert_eq!(c.next_ns() - next, 896 * 1_000_000_000 / 48_000);
}

#[test]
fn a_stream_held_up_goes_on_from_now() {
    let mut c = MediaClock::new(48_000, 0);
    c.sent(896, 896, 0);
    // Held up for half a second: not every packet it owes at once.
    let now = 500 * MS;
    c.sent(896, 896, now);
    let mut burst = 0;
    while c.due(now) {
        c.sent(896, 896, now);
        burst += 1;
    }
    assert!(burst <= 3, "{burst}");
}

#[test]
fn what_is_heard_follows_the_sink_s_delay() {
    let mut c = MediaClock::new(48_000, 0);
    for _ in 0..10 {
        c.sent(960, 960, 0);
    }
    // Nothing yet heard: all in flight, the sink's delay on top.
    assert_eq!(c.played(0, USUAL_DELAY_NS), 0);
    // A second on, all of it.
    assert_eq!(c.played(1000 * MS, USUAL_DELAY_NS), 9600);
    // Never back, though the stream starts again.
    c.restart(1000 * MS);
    assert_eq!(c.played(1000 * MS, USUAL_DELAY_NS), 9600);
    // Silence sent for an underrun is not the mixer's.
    c.sent(960, 0, 1000 * MS);
    assert_eq!(c.played(5000 * MS, 0), 9600);
    assert_eq!(c.latency(5000 * MS, 0), 0);
}
