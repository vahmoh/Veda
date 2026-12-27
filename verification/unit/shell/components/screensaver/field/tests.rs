// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `screensaver::field`.

use super::*;
use gfx::Bitmap;

fn drawn(field: &mut Field, w: i32, h: i32) -> Bitmap {
    let mut b = Bitmap::new(w, h);
    field.draw(&mut Canvas::for_bitmap(&mut b));
    b
}

#[test]
fn the_pattern_spreads_its_thresholds() {
    let mut all: Vec<i32> = BAYER.iter().flatten().copied().collect();
    all.sort();
    let expected: Vec<i32> = (0..64).map(|b| (2 * b + 1) * 512).collect();
    assert_eq!(all, expected);
}

#[test]
fn it_covers_the_screen_opaque() {
    for (w, h, s) in [(1280, 800, 4), (1366, 768, 4), (1920, 1200, 6), (7, 5, 4), (1, 1, 8), (333, 17, 1)] {
        let mut f = Field::new(w, h, s);
        f.paint(|_| (), |_, x, y| [x / w as f32, y / h as f32, 0.5]);
        let b = drawn(&mut f, w, h);
        assert!(b.pixels.iter().all(|p| p >> 24 == 0xFF), "{w}x{h}");
    }
}

#[test]
fn a_flat_colour_stays_flat_and_a_ramp_rises() {
    let mut f = Field::new(64, 16, 4);
    f.paint(|_| (), |_, _, _| [0.5, 0.25, 1.0]);
    let b = drawn(&mut f, 64, 16);
    // 127.5 dithers between 127 and 128, half and half.
    let reds: Vec<u32> = b.pixels.iter().map(|p| (p >> 16) & 0xFF).collect();
    assert!(reds.iter().all(|&r| r == 127 || r == 128));
    let high = reds.iter().filter(|&&r| r == 128).count();
    assert_eq!(high * 2, reds.len());
    assert!(b.pixels.iter().all(|p| p & 0xFF == 255));
    // A ramp across: each column's average is no less than the last's.
    let mut f = Field::new(256, 8, 4);
    f.paint(|_| (), |_, x, _| [x / 256.0, 0.0, 0.0]);
    let b = drawn(&mut f, 256, 8);
    let mean = |x: i32| (0..8).map(|y| (b.get(x, y) >> 16) & 0xFF).sum::<u32>();
    assert!((1..256).all(|x| mean(x) + 8 >= mean(x - 1)));
    assert!(mean(0) < 8 && mean(255) > 240 * 8);
}

#[test]
fn exposure_keeps_light_in_range() {
    assert_eq!(expose([0.0; 3], 1.0), [0.0; 3]);
    let bright = expose([10.0, 1.0, 0.1], 1.0);
    assert!(bright.iter().all(|&v| (0.0..=1.0).contains(&v)));
    assert!(bright[0] > bright[1] && bright[1] > bright[2]);
    for x in [-0.01f32, -0.5, -1.0, -3.3, -10.0] {
        assert!((fast_exp(x) - libm::expf(x)).abs() < 2e-3 * libm::expf(x).max(1e-3), "{x}");
    }
}
