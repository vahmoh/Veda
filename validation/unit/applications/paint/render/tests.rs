// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::render`.

use super::*;
use crate::brush::filled;

fn render(r: &mut Renderer, picture: &Bitmap, view: View) -> Bitmap {
    let mut out = filled(100, 80, 0xFF11_1111);
    r.draw(&mut Canvas::for_bitmap(&mut out), picture, &view, Rect::new(10, 10, 80, 60));
    out
}

#[test]
fn pixels_at_one_to_one_and_zoomed_in() {
    let mut p = filled(20, 10, 0xFF00_00FF);
    p.pixels[0] = 0xFFFF_0000;
    let mut r = Renderer::default();
    let out = render(&mut r, &p, View { zoom: 1.0, origin: (5.0, 5.0) });
    assert_eq!(out.get(15, 15), 0xFFFF_0000);
    assert_eq!(out.get(16, 15), 0xFF00_00FF);
    assert_eq!(out.get(14, 15), 0xFF11_1111, "outside the picture");
    assert_eq!(out.get(9, 40), 0xFF11_1111, "outside the viewport");
    let out = render(&mut r, &p, View { zoom: 4.0, origin: (0.0, 0.0) });
    assert_eq!(out.get(13, 13), 0xFFFF_0000);
    assert_eq!(out.get(14, 13), 0xFF00_00FF);
}

#[test]
fn zoomed_out_pixels_are_averages_and_follow_changes() {
    // Black and white stripes a pixel wide: grey at a quarter.
    let mut p = Bitmap::new(64, 64);
    for (i, px) in p.pixels.iter_mut().enumerate() {
        *px = if i % 2 == 0 { 0xFF00_0000 } else { 0xFFFF_FFFF };
    }
    let mut r = Renderer::default();
    let out = render(&mut r, &p, View { zoom: 0.25, origin: (0.0, 0.0) });
    let grey = out.get(12, 12);
    assert!((grey & 0xFF).abs_diff(128) <= 1, "{grey:08x}");
    // A change shows once it is reported.
    for px in &mut p.pixels[..64 * 8] {
        *px = 0xFFFF_0000;
    }
    r.changed(Some(Rect::new(0, 0, 64, 8)));
    let out = render(&mut r, &p, View { zoom: 0.25, origin: (0.0, 0.0) });
    assert_eq!(out.get(10, 10), 0xFFFF_0000);
    assert!((out.get(12, 14) & 0xFF).abs_diff(128) <= 1, "below the change");
}

#[test]
fn transparency_shows_a_checkerboard() {
    let p = filled(40, 40, 0);
    let mut r = Renderer::default();
    let out = render(&mut r, &p, View { zoom: 1.0, origin: (0.0, 0.0) });
    assert_eq!(out.get(10, 10), LIGHT);
    assert_eq!(out.get(18, 10), DARK);
    assert_eq!(out.get(18, 18), LIGHT);
}
