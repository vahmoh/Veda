// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::fill`.

use super::*;
use crate::brush::filled;

/// A white picture with a black square outline from (10, 10) to (29, 29).
fn boxed() -> Bitmap {
    let mut b = filled(40, 40, 0xFFFF_FFFF);
    for i in 10..30 {
        for (x, y) in [(i, 10), (i, 29), (10, i), (29, i)] {
            b.pixels[(y * 40 + x) as usize] = 0xFF00_0000;
        }
    }
    b
}

#[test]
fn a_fill_stays_inside_its_outline() {
    let mut b = boxed();
    let a = area(&b, 20, 20, 0, Reach::Contiguous, false).unwrap();
    assert_eq!(a.count(), 18 * 18);
    assert_eq!(a.bounds, Rect::new(11, 11, 18, 18));
    let mut h = History::new(1 << 20);
    h.begin("Fill", &b);
    paint(&mut b, &mut h, &a, Color::hex(0xFF0000), 255);
    h.commit();
    assert_eq!(b.get(20, 20), 0xFFFF_0000);
    assert_eq!(b.get(11, 28), 0xFFFF_0000);
    assert_eq!(b.get(10, 20), 0xFF00_0000, "the outline");
    assert_eq!(b.get(5, 5), 0xFFFF_FFFF, "outside");
    // Outside, the fill goes round the box.
    let a = area(&b, 0, 0, 0, Reach::Contiguous, false).unwrap();
    assert_eq!(a.count(), 40 * 40 - 20 * 20);
    assert!(area(&b, 40, 0, 0, Reach::Contiguous, false).is_none());
}

#[test]
fn tolerance_and_reach() {
    let mut b = boxed();
    b.pixels[0] = 0xFFFA_FAFA;
    assert_eq!(area(&b, 1, 1, 0, Reach::Contiguous, false).unwrap().count(), 40 * 40 - 400 - 1);
    assert_eq!(area(&b, 1, 1, 10, Reach::Contiguous, false).unwrap().count(), 40 * 40 - 400);
    // Every white pixel, inside the box too.
    assert_eq!(area(&b, 1, 1, 10, Reach::Global, false).unwrap().count(), 40 * 40 - 76);
}

#[test]
fn soft_edges_fill_nearly_matching_neighbours_in_part() {
    let mut b = boxed();
    // An anti-aliased edge: grey inside the outline.
    for i in 11..29 {
        b.pixels[(11 * 40 + i) as usize] = 0xFFE0_E0E0;
    }
    let a = area(&b, 20, 20, 0, Reach::Contiguous, true).unwrap();
    let edge = a.at(20, 11);
    assert!(edge > 0 && edge < 255, "{edge}");
    assert_eq!(a.at(20, 10), 0, "the outline itself is far from white");
    assert_eq!(a.at(20, 20), 255);
}

#[test]
fn a_translucent_fill_mixes_and_a_transparent_one_clears() {
    let mut b = boxed();
    let mut h = History::new(1 << 20);
    let a = area(&b, 20, 20, 0, Reach::Contiguous, false).unwrap();
    h.begin("Fill", &b);
    paint(&mut b, &mut h, &a, Color::BLACK, 128);
    assert!((b.get(20, 20) & 0xFF).abs_diff(127) <= 1);
    h.abort(&mut b);
    h.begin("Fill", &b);
    paint(&mut b, &mut h, &a, Color::TRANSPARENT, 255);
    assert_eq!(b.get(20, 20), 0);
}
