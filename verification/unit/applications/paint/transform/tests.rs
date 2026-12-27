// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::transform`.

use super::*;

/// A 3 by 2 picture whose pixels are their indices.
fn numbered() -> Bitmap {
    Bitmap { width: 3, height: 2, pixels: (0..6).map(|i| 0xFF00_0000 | i).collect() }
}

fn ids(b: &Bitmap) -> Vec<u32> {
    b.pixels.iter().map(|p| p & 0xFF).collect()
}

#[test]
fn turns_and_mirrors() {
    // 0 1 2      3 0       2 5
    // 3 4 5  cw: 4 1  ccw: 1 4
    //            5 2       0 3
    let b = numbered();
    let cw = rotate_cw(&b);
    assert_eq!((cw.width, cw.height, ids(&cw)), (2, 3, alloc::vec![3, 0, 4, 1, 5, 2]));
    assert_eq!(ids(&rotate_ccw(&b)), [2, 5, 1, 4, 0, 3]);
    assert_eq!(ids(&rotate_ccw(&rotate_cw(&b))), ids(&b));
    let mut half = b.clone();
    rotate_half(&mut half);
    assert_eq!(ids(&half), [5, 4, 3, 2, 1, 0]);
    let mut h = b.clone();
    flip_horizontal(&mut h);
    assert_eq!(ids(&h), [2, 1, 0, 5, 4, 3]);
    let mut v = b.clone();
    flip_vertical(&mut v);
    assert_eq!(ids(&v), [3, 4, 5, 0, 1, 2]);
}

#[test]
fn canvases_grow_and_shrink_round_the_anchor() {
    let b = numbered();
    let big = canvas_size(&b, 5, 4, Anchor::Center, 0);
    assert_eq!(big.get(1, 1), 0xFF00_0000, "centred: one pixel in, one down");
    assert_eq!(big.get(0, 0), 0);
    let corner = canvas_size(&b, 5, 4, Anchor::BottomRight, 0xFFFF_FFFF);
    assert_eq!(corner.get(4, 3), 0xFF00_0005);
    assert_eq!(corner.get(0, 0), 0xFFFF_FFFF);
    let small = canvas_size(&b, 2, 1, Anchor::TopLeft, 0);
    assert_eq!(ids(&small), [0, 1]);
    assert_eq!(Anchor::named("Top Right"), Some(Anchor::TopRight));
    assert_eq!(Anchor::named("middle"), Some(Anchor::Center));
}

#[test]
fn resizing() {
    let b = numbered();
    let doubled = resize(&b, 6, 4, Resample::Pixelated);
    assert_eq!(ids(&doubled)[..6], [0, 0, 1, 1, 2, 2]);
    assert_eq!(ids(&doubled)[18..], [3, 3, 4, 4, 5, 5]);
    let flat = crate::brush::filled(40, 30, 0xFF33_6699);
    let smooth = resize(&flat, 17, 9, Resample::Smooth);
    assert_eq!((smooth.width, smooth.height), (17, 9));
    assert!(smooth.pixels.iter().all(|&p| p == 0xFF33_6699), "a flat colour stays itself");
    assert_eq!(resize(&b, 0, -5, Resample::Smooth).width, 1);
}
