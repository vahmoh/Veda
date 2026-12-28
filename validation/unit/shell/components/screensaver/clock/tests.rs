// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `screensaver::clock`.

use super::*;

#[test]
fn the_time_stays_well_inside_the_screen() {
    for (w, h) in [(1280, 800), (3840, 2160), (640, 480), (320, 200)] {
        let s = size(h);
        for minute in 0..2000u64 {
            let (x, y) = place(w, h, minute);
            let half = s * 1.6;
            assert!(x - half > 0.0 && x + half < w as f32, "{w}x{h} {minute}: {x}");
            assert!(y - s > 0.0 && y + s * (1.0 + DATE_SCALE * 2.0) < h as f32, "{w}x{h} {minute}: {y}");
        }
    }
}

#[test]
fn it_moves_every_minute() {
    for minute in 0..2000u64 {
        assert_ne!(place(1280, 800, minute), place(1280, 800, minute + 1));
        assert_eq!(place(1280, 800, minute), place(1280, 800, minute));
    }
}

#[test]
fn it_fades_between_minutes() {
    assert_eq!(alpha(0.0), 0.0);
    assert_eq!(alpha(30.0), 1.0);
    assert_eq!(alpha(60.0), 0.0);
    assert!(alpha(FADE_S / 2.0) > 0.2 && alpha(FADE_S / 2.0) < 0.8);
    assert!(alpha(60.0 - FADE_S / 2.0) < 0.8);
}
