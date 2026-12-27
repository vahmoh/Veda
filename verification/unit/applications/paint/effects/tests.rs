// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::effects`.

use super::*;
use crate::brush::filled;

#[test]
fn colour_effects() {
    let mut b = filled(4, 4, 0xFF20_8040);
    apply(&mut b, Rect::new(0, 0, 2, 4), Effect::Invert);
    assert_eq!(b.get(0, 0), 0xFFDF_7FBF);
    assert_eq!(b.get(3, 0), 0xFF20_8040, "outside the area");
    apply(&mut b, Rect::new(0, 0, i32::MAX, i32::MAX), Effect::Invert);
    assert_eq!(b.get(0, 0), 0xFF20_8040, "twice is nothing");
    let mut g = filled(1, 1, 0xFFFF_0000);
    apply(&mut g, Rect::new(0, 0, i32::MAX, i32::MAX), Effect::Grayscale);
    assert_eq!(g.get(0, 0), 0xFF36_3636);
    let mut s = filled(1, 1, 0xFF80_8080);
    apply(&mut s, Rect::new(0, 0, i32::MAX, i32::MAX), Effect::Sepia);
    let p = s.get(0, 0);
    assert!((p >> 16 & 0xFF) > (p >> 8 & 0xFF) && (p >> 8 & 0xFF) > (p & 0xFF), "warm: {p:08x}");
    // Transparency stays; colours under it change as their straight colours would.
    let mut t = filled(1, 1, 0x8080_0000);
    apply(&mut t, Rect::new(0, 0, i32::MAX, i32::MAX), Effect::Invert);
    assert_eq!(t.get(0, 0), 0x8000_8080);
}

#[test]
fn brightness_and_contrast() {
    let mut b = filled(1, 1, 0xFF80_4020);
    apply(&mut b, Rect::new(0, 0, i32::MAX, i32::MAX), Effect::BrightnessContrast(20, 0));
    assert_eq!(b.get(0, 0), 0xFFB3_7353);
    let mut flat = filled(1, 1, 0xFF20_E080);
    apply(&mut flat, Rect::new(0, 0, i32::MAX, i32::MAX), Effect::BrightnessContrast(0, -100));
    assert_eq!(flat.get(0, 0), 0xFF80_8080, "no contrast: grey");
    let mut none = filled(1, 1, 0xFF20_E080);
    apply(&mut none, Rect::new(0, 0, i32::MAX, i32::MAX), Effect::BrightnessContrast(0, 0));
    assert_eq!(none.get(0, 0), 0xFF20_E080);
}

#[test]
fn blur_and_sharpen() {
    // A white square on black: blurring softens its edge, sharpening steepens it.
    let mut b = filled(40, 40, 0xFF00_0000);
    for y in 10..30 {
        for x in 10..30 {
            b.pixels[y * 40 + x] = 0xFFFF_FFFF;
        }
    }
    let mut blurred = b.clone();
    apply(&mut blurred, Rect::new(0, 0, i32::MAX, i32::MAX), Effect::Blur(3));
    let edge = blurred.get(10, 20) & 0xFF;
    assert!(edge > 60 && edge < 230, "{edge}");
    assert_eq!(blurred.get(20, 20), 0xFFFF_FFFF);
    let mut sharpened = blurred.clone();
    apply(&mut sharpened, Rect::new(0, 0, i32::MAX, i32::MAX), Effect::Sharpen(1.0));
    assert!((sharpened.get(5, 20) & 0xFF) < (blurred.get(5, 20) & 0xFF), "darker on the dark side");
    assert!((sharpened.get(13, 20) & 0xFF) > (blurred.get(13, 20) & 0xFF), "lighter on the light side");
    // Only the area changes.
    let mut part = b.clone();
    apply(&mut part, Rect::new(0, 0, 20, 40), Effect::Blur(4));
    assert_eq!(part.get(29, 20), 0xFFFF_FFFF);
    assert_ne!(part.get(10, 20), 0xFFFF_FFFF);
}
