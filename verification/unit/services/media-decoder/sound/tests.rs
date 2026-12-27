// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `media_decoder::sound`.

extern crate std;

use super::*;

#[test]
fn exact_seeks_start_on_the_target() {
    // 48 kHz: 20 ms is 960 frames.
    assert_eq!(frames_before(1_000_000, 4096, 48_000, 1_020_000), 960);
    assert_eq!(frames_before(1_000_000, 100, 48_000, 1_020_000), 100, "all of it is before");
    assert_eq!(frames_before(1_000_000, 100, 48_000, 999_000), 0, "it starts after the target");
    // Rounded up: never a frame before the target.
    assert_eq!(frames_before(0, 4096, 44_100, 1), 1);
    assert_eq!(frames_before(i64::MIN, 10, 48_000, i64::MAX), 10);
}

#[test]
fn chunks_follow_on() {
    assert_eq!(follow(None, 5, 960, 48_000), Follow::Jump);
    assert_eq!(follow(Some(1_000_000), 1_010_000, 960, 48_000), Follow::Continue);
    assert_eq!(follow(Some(1_000_000), 1_500_000, 960, 48_000), Follow::Gap(24_000));
    assert_eq!(follow(Some(1_000_000), 990_000 - 15_000, 1_920, 48_000), Follow::Overlap(1_200));
    assert_eq!(follow(Some(10_000_000), 1_000_000, 960, 48_000), Follow::Jump);
    assert_eq!(follow(Some(0), 60_000_000, 960, 48_000), Follow::Jump, "too long a gap to fill");
    assert_eq!(duration_us(48_000, 48_000), 1_000_000);
}
