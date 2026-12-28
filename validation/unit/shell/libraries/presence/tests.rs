// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `shell_common::presence`.

use super::*;

#[test]
fn the_ring_is_drawn_round_its_centre() {
    let mut b = gfx::Bitmap::new(100, 100);
    ring(&mut Canvas::for_bitmap(&mut b), 50.0, 50.0, 30.0, 6.0, 0.0, 0.0, Color::WHITE);
    let alpha = |x: i32, y: i32| b.get(x, y) >> 24;
    // On the band, all round it; nothing in the hole or beyond.
    for (x, y) in [(80, 50), (20, 50), (50, 80), (50, 20)] {
        assert_eq!(alpha(x, y), 255, "({x}, {y})");
    }
    assert_eq!(alpha(50, 50), 0);
    assert_eq!(alpha(50, 90), 0);
}

#[test]
fn the_coil_turned_to_face_the_viewer_is_the_rings_size() {
    // Its near end, as large as it then appears, is the ring.
    let r = 64.0;
    assert!((coil_scale(r) * WIND * NEAR - r).abs() < 1e-3);
}
