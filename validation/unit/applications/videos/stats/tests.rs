// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videos::stats`.

use super::*;

#[test]
fn a_line_says_how_it_went() {
    let mut s = PlaybackStats::new(0);
    s.shown = 238;
    s.dropped = 2;
    s.presents = 240;
    for k in 0..100 {
        s.offset(k * 1000 + 5_000, k * 1000);
    }
    s.drawn(2_000_000, 500_000);
    assert_eq!(s.sync(), Some((5_000, 5_000)));
    assert!(!s.out_of_sync());
    let line = s.line(10_000_000_000);
    assert_eq!(
        line,
        "238 pictures shown, 2 dropped (0.8%), 0 late, A/V offset mean +5 ms, p95 5 ms, 24 presents/s, draw 2.0 ms (blit 0.5 ms)"
    );
}

#[test]
fn hostile_times_and_counts_do_not_overflow() {
    let mut s = PlaybackStats::new(0);
    s.offset(i64::MIN, i64::MAX);
    s.offset(i64::MAX, i64::MIN);
    assert_eq!(s.sync(), Some(((i32::MIN as i64 + i32::MAX as i64) / 2, i32::MIN.unsigned_abs() as i64)));
    s.shown = u32::MAX;
    s.add_dropped(u32::MAX);
    s.add_dropped(1);
    assert_eq!(s.dropped, u32::MAX);
    assert!(s.line(1).starts_with("4294967295 pictures shown, 4294967295 dropped (50.0%)"));
    s.drawn(u64::MAX, u64::MAX);
    s.drawn(1, 1);
}

#[test]
fn out_of_step_is_noticed() {
    let mut s = PlaybackStats::new(0);
    for k in 0..100 {
        s.offset(0, if k % 10 == 0 { 200_000 } else { 0 });
    }
    let (mean, p95) = s.sync().unwrap();
    assert_eq!(mean, -20_000);
    assert_eq!(p95, 200_000);
    assert!(s.out_of_sync());
    assert_eq!(PlaybackStats::new(0).sync(), None);
}
