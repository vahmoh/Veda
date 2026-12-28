// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videos::pacing`.

use super::*;

const P: u64 = 13_333_333; // 75 Hz

/// A compositor flipping at 75 Hz with a lead of `lead`: when a frame
/// presented at `t` is seen (blanks at multiples of P).
fn seen(t: u64, lead: u64) -> u64 {
    (t + lead).div_ceil(P) * P
}

#[test]
fn it_learns_the_lead() {
    let mut p = Pacer::new();
    let lead = 4_000_000;
    let mut presented = 1_000_000_000u64;
    for k in 0..40u64 {
        // Presents land anywhere in the period.
        presented += P + (k * 3_700_000) % P;
        let s = seen(presented, lead);
        p.observe(Timing { presented_ns: presented, seen_ns: s, period_ns: P });
    }
    assert_eq!(p.period(), P);
    assert!(p.lead().abs_diff(lead) < 1_500_000, "lead {} for {}", p.lead(), lead);
    // A present a millisecond after a blank is seen where the compositor
    // would show it: at the next one.
    let blank = seen(presented, lead) + P;
    let now = blank + 1_000_000;
    assert_eq!(p.seen_if_presented(now), seen(now, lead));
    assert_eq!(p.seen_if_presented(now), blank + P);
}

#[test]
fn waking_in_time_for_the_nearest_blank() {
    let mut p = Pacer::new();
    let lead = 3_000_000;
    let mut t = 2_000_000_000u64;
    for k in 0..30u64 {
        t += P + (k * 1_900_000) % P;
        p.observe(Timing { presented_ns: t, seen_ns: seen(t, lead), period_ns: P });
    }
    // A picture due on screen at `due`: woken at `w` and presented
    // there, it is seen at the blank nearest `due`.
    for due in (t + 5 * P..t + 9 * P).step_by(2_345_678) {
        let w = p.wake_for(due, t);
        let shown = seen(w, lead);
        assert!(shown.abs_diff(due) <= P / 2 + 1, "due {due}, seen {shown}");
    }
}

#[test]
fn repeated_and_busy_frames_teach_nothing() {
    let mut p = Pacer::new();
    let t = Timing { presented_ns: 100, seen_ns: 5_000_100, period_ns: P };
    p.observe(t);
    let lead = p.lead();
    p.observe(t);
    assert_eq!(p.count, 1);
    // Presented before the last frame was seen: composed late, not idle.
    p.observe(Timing { presented_ns: 200, seen_ns: 5_000_100 + P, period_ns: P });
    assert_eq!((p.count, p.lead()), (1, lead));
    assert!(p.seen_if_presented(0) >= 5_000_100 + P);
    p.note_draw(2_000_000);
    p.note_draw(2_000_000);
    assert_eq!(p.draw_ns, 2_000_000);
}
