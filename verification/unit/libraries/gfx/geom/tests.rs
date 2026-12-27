// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gfx::geom`.

use super::*;

#[test]
fn rectangles_near_the_ends_of_i32_do_not_wrap() {
    let far = Rect::new(i32::MAX - 10, i32::MAX - 10, 100, 100);
    assert_eq!((far.right(), far.bottom()), (i32::MAX, i32::MAX));
    assert!(far.contains(i32::MAX - 1, i32::MAX - 1));
    assert!(!far.contains(0, 0));
    let screen = Rect::new(0, 0, 1280, 800);
    assert!(far.intersect(&screen).is_empty());
    assert_eq!(screen.translate(i32::MAX, 0).x, i32::MAX);
    assert_eq!(Rect::new(i32::MIN, 0, 10, 10).inflate(5).x, i32::MIN);
    assert_eq!(screen.inflate(i32::MAX).w, i32::MAX);
    assert_eq!(screen.inset(i32::MIN, 0, 0, 0).w, i32::MAX);
    assert_eq!(Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX).union(&far).w, i32::MAX);
    // Within range, as before.
    assert_eq!(screen.intersect(&Rect::new(1200, 700, 200, 200)), Rect::new(1200, 700, 80, 100));
    assert_eq!(screen.centered(80, 40), Rect::new(600, 380, 80, 40));
    assert_eq!(screen.inset(10, 20, 30, 40), Rect::new(10, 20, 1240, 740));
}

#[test]
fn what_lies_outside_holes_is_covered_once() {
    let r = Rect::new(2, 3, 20, 16);
    let cases: [&[Rect]; 6] = [
        &[],
        &[Rect::new(6, 7, 5, 4)],
        // Across an edge, and beyond it altogether.
        &[Rect::new(-4, 10, 10, 30), Rect::new(40, 0, 5, 5)],
        // Several, side by side and one in another's band.
        &[Rect::new(4, 4, 4, 4), Rect::new(8, 4, 6, 10), Rect::new(16, 14, 3, 3)],
        // The same twice, and all of it.
        &[Rect::new(6, 7, 5, 4), Rect::new(6, 7, 5, 4)],
        &[Rect::new(0, 0, 30, 30)],
    ];
    for holes in cases {
        let parts = r.without(holes);
        assert!(parts.iter().all(|p| !p.is_empty()));
        for y in -2..24 {
            for x in -2..26 {
                let outside = r.contains(x, y) && !holes.iter().any(|h| h.contains(x, y));
                let n = parts.iter().filter(|p| p.contains(x, y)).count();
                assert_eq!(n, usize::from(outside), "({x}, {y}) without {holes:?}: {parts:?}");
            }
        }
    }
    assert!(Rect::default().without(&[]).is_empty());
}
