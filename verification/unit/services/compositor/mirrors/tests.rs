// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compositor::mirrors`.

use super::*;

#[test]
fn a_picture_keeps_its_shape_and_is_centred() {
    // Wider than the place: as wide as it, centred up and down.
    assert_eq!(fit((880, 560), (300, 170)), Rect::new(16, 0, 267, 170));
    assert_eq!(fit((1000, 200), (300, 170)), Rect::new(0, 55, 300, 60));
    // Never scaled up.
    assert_eq!(fit((100, 50), (300, 170)), Rect::new(100, 60, 100, 50));
    assert_eq!(fit((0, 50), (300, 170)), Rect::default());
    assert_eq!(fit((100, 50), (0, 170)), Rect::default());
    // A sliver keeps a pixel.
    assert_eq!(fit((100_000, 1), (300, 170)).h, 1);
}

/// A source of `w` x `h` whose pixel (x, y) is `f(x, y)`, as rows.
fn source(w: i32, h: i32, f: impl Fn(i32, i32) -> u32) -> impl FnMut(i32, i32, &mut [u32]) -> bool {
    move |y, x0, out: &mut [u32]| {
        if y < 0 || y >= h || x0 < 0 || x0 + out.len() as i32 > w {
            return false;
        }
        for (i, p) in out.iter_mut().enumerate() {
            *p = f(x0 + i as i32, y);
        }
        true
    }
}

#[test]
fn each_pixel_is_the_mean_of_those_it_covers() {
    // Stripes one pixel wide, black and white: grey, halved.
    let mut row = source(8, 4, |x, _| if x % 2 == 0 { 0xFF00_0000 } else { 0xFFFF_FFFF });
    let mut out = [0u32; 4 * 2];
    let at = fit((8, 4), (4, 2));
    assert_eq!(at, Rect::new(0, 0, 4, 2));
    scale(&mut out, (4, 2), at, (8, 4), None, 0x123456, true, &mut row);
    assert!(out.iter().all(|&p| p == 0xFF7F_7F7F), "{out:x?}");
    // An opaque source's alpha is not its own.
    let mut row = source(2, 2, |_, _| 0x0040_8000);
    let mut out = [0u32; 1];
    scale(&mut out, (1, 1), Rect::new(0, 0, 1, 1), (2, 2), None, 0, true, &mut row);
    assert_eq!(out, [0xFF40_8000]);
}

#[test]
fn a_translucent_source_shows_the_background_through_it() {
    // Half-transparent black over white.
    let mut row = source(2, 2, |_, _| 0x8000_0000);
    let mut out = [0u32; 1];
    scale(&mut out, (1, 1), Rect::new(0, 0, 1, 1), (2, 2), None, 0xFFFFFF, false, &mut row);
    assert_eq!(out, [0xFF7F_7F7F]);
}

#[test]
fn the_background_surrounds_the_picture() {
    let mut row = source(4, 2, |_, _| 0xFF00_00FF);
    let (place, bg) = ((6, 4), 0x00FF00);
    let at = fit((4, 2), place);
    assert_eq!(at, Rect::new(1, 1, 4, 2));
    let mut out = [0u32; 24];
    scale(&mut out, place, at, (4, 2), None, bg, true, &mut row);
    for y in 0..4 {
        for x in 0..6 {
            let inside = at.contains(x, y);
            assert_eq!(out[(y * 6 + x) as usize], if inside { 0xFF00_00FF } else { 0xFF00_FF00 }, "{x},{y}");
        }
    }
}

#[test]
fn only_what_changed_is_made_again() {
    let (place, at) = ((10, 10), Rect::new(0, 0, 10, 10));
    let mut out = [0u32; 100];
    let mut white = source(100, 100, |_, _| 0xFFFF_FFFF);
    scale(&mut out, place, at, (100, 100), None, 0, true, &mut white);
    // A line printed at the bottom of the source changes its last row
    // alone, and the rows read are those it covers.
    let mut read = Vec::new();
    let mut black = |y: i32, x0: i32, line: &mut [u32]| {
        read.push((y, x0, line.len()));
        line.fill(0xFF00_0000);
        true
    };
    scale(&mut out, place, at, (100, 100), Some(Rect::new(0, 95, 100, 5)), 0, true, &mut black);
    assert!(out[..90].iter().all(|&p| p == 0xFFFF_FFFF));
    assert!(out[90..].iter().all(|&p| p == 0xFF00_0000));
    assert_eq!(read, (90..100).map(|y| (y, 0, 100)).collect::<Vec<_>>());
    // Nothing of the source: nothing is made.
    let mut none = |_: i32, _: i32, _: &mut [u32]| -> bool { panic!("nothing to read") };
    scale(&mut out, place, at, (100, 100), Some(Rect::new(200, 0, 5, 5)), 0, true, &mut none);
}

#[test]
fn rows_the_source_lacks_are_its_background() {
    let mut row = source(4, 2, |_, _| 0xFFFF_FFFF);
    let mut out = [0u32; 2];
    // A source said to be taller than its buffer (mid-resize).
    scale(&mut out, (2, 1), Rect::new(0, 0, 2, 1), (4, 4), None, 0x000000, true, &mut row);
    assert!(out.iter().all(|&p| p == 0xFF7F_7F7F), "{out:x?}");
}

#[test]
fn a_place_too_small_for_the_buffer_is_left_alone() {
    let mut out = [0u32; 3];
    let mut row = |_: i32, _: i32, _: &mut [u32]| -> bool { panic!("no room") };
    scale(&mut out, (2, 2), Rect::new(0, 0, 2, 2), (4, 4), None, 0, true, &mut row);
    assert_eq!(out, [0; 3]);
}
