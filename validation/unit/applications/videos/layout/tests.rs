// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videos::layout`.

use super::*;

#[test]
fn videos_are_letterboxed() {
    assert_eq!(fit_frame(1280, 720, 1100, 640), Frame { x: 0, y: 10, w: 1100, h: 619 });
    // Portrait in a landscape window: pillarboxed.
    assert_eq!(fit_frame(360, 640, 1280, 800), Frame { x: 415, y: 0, w: 450, h: 800 });
    assert_eq!(fit_frame(640, 360, 0, 100), Frame::default());
}

#[test]
fn output_sizes_keep_within_the_screen() {
    assert_eq!(output_size(Frame { x: 0, y: 0, w: 1100, h: 619 }, 1920, 1080), (1100, 619));
    assert_eq!(output_size(Frame { x: 0, y: 0, w: 3000, h: 1688 }, 1920, 1080), (1919, 1080));
    assert_eq!(output_size(Frame { x: 0, y: 0, w: 2, h: 3 }, 1920, 1080), (16, 16));
    // The screen not known yet: the frame's own size.
    assert_eq!(output_size(Frame { x: 0, y: 0, w: 1100, h: 619 }, 0, 0), (1100, 619));
}

#[test]
fn pools_are_sized_by_rate_and_budget() {
    assert_eq!(slots(1280, 720, 24, 1), 7);
    assert_eq!(slots(640, 360, 30, 1), 8, "a quarter second at 30 fps, capped");
    assert_eq!(slots(1920, 1080, 60, 1), 6, "the budget: 48 MiB of 8 MiB pictures");
    assert_eq!(slots(2560, 1600, 60, 1), 3);
    assert_eq!(slots(320, 180, 0, 0), 8);
}
