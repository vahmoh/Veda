// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::policy`.

use super::*;

#[test]
fn audio_devices_get_the_usual_pin() {
    assert_eq!(automatic_pin(Class(0x240404)), Some("0000"));
    // Headphones of another make, a car kit.
    assert_eq!(automatic_pin(Class(0x200418)), Some("0000"));
    assert_eq!(automatic_pin(Class(0x200420)), Some("0000"));
    assert_eq!(automatic_pin(Class(0x002540)), None, "a keyboard shows the user what to type");
    assert_eq!(automatic_pin(Class(0x5A020C)), None);
}

#[test]
fn reconnection_slows_then_stops() {
    let mut r = Reconnect::after_loss(0);
    assert_eq!(r.due_ms, 1_000);
    let mut waits = alloc::vec![];
    let mut now = 0;
    while let Some(next) = r.failed(now) {
        waits.push(next.due_ms - now);
        now = next.due_ms;
        r = next;
    }
    assert_eq!(waits, [2_000, 4_000, 8_000, 16_000, 32_000, 60_000]);
}

#[test]
fn the_bitrate_follows_the_link() {
    let mut b = Bitrate::new(51, 2, 0);
    assert_eq!(b.congested(500), None, "too soon after the start");
    assert_eq!(b.congested(2_000), Some(43));
    assert_eq!(b.congested(2_500), None, "too soon after the last change");
    assert_eq!(b.congested(4_000), Some(35));
    for t in [6_000, 8_000, 10_000] {
        b.congested(t);
    }
    assert_eq!(b.bitpool, 18, "not below the least");
    assert_eq!(b.congested(20_000), None);
    // Quiet for ten seconds: up again, a step at a time.
    assert_eq!(b.tick(25_000), None);
    assert_eq!(b.tick(30_000), Some(22));
    assert_eq!(b.tick(40_000), Some(26));
    let mut top = Bitrate::new(51, 2, 0);
    assert_eq!(top.tick(100_000), None, "not above where it started");
    // A sink whose least bitpool is above the least kept.
    assert_eq!(Bitrate::new(35, 30, 0).floor, 30);
}
