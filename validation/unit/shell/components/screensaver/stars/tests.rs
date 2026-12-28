// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `screensaver::stars`.

use super::*;
use gfx::Bitmap;

#[test]
fn stars_light_the_sky_and_twinkle() {
    let stars = Stars::new(300, 4, |_, v| 1.0 - v);
    let draw = |t: f32| {
        let mut b = Bitmap::filled(320, 200, 0xFF00_0000);
        stars.draw(&mut Canvas::for_bitmap(&mut b), t, 1.0, (0.0, 0.0), |_, _| 1.0);
        b
    };
    let (a, b) = (draw(0.0), draw(1.7));
    let lit = |b: &Bitmap| b.pixels.iter().filter(|&&p| p & 0xFF_FFFF != 0).count();
    assert!(lit(&a) > 300);
    assert!(a.pixels != b.pixels);
    // More at the top, where the density is.
    let top: u32 = a.pixels[..320 * 50].iter().map(|p| p & 0xFF).sum();
    let bottom: u32 = a.pixels[320 * 150..].iter().map(|p| p & 0xFF).sum();
    assert!(top > bottom * 2, "{top} {bottom}");
    // Opaque still.
    assert!(a.pixels.iter().all(|p| p >> 24 == 0xFF));
}

#[test]
fn hidden_stars_are_not_drawn() {
    let stars = Stars::new(200, 1, |_, _| 1.0);
    let mut b = Bitmap::filled(64, 64, 0xFF00_0000);
    stars.draw(&mut Canvas::for_bitmap(&mut b), 0.0, 1.0, (10.0, 5.0), |_, _| 0.0);
    assert!(b.pixels.iter().all(|&p| p == 0xFF00_0000));
}
