// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `calculator::keypad`.

use super::*;

#[test]
fn keypads_tile_their_grids() {
    for mode in Mode::ALL {
        for (second, hyperbolic) in [(false, false), (true, true)] {
            for base in Base::ALL {
                let l = layout(mode, Options { second, hyperbolic, base });
                let mut taken = alloc::vec![false; l.cols as usize * l.rows as usize];
                for p in &l.pads {
                    assert!(p.col < l.cols && p.row + p.rows <= l.rows, "{mode:?}: {:?}", p.label);
                    for r in p.row..p.row + p.rows {
                        let cell = &mut taken[r as usize * l.cols as usize + p.col as usize];
                        assert!(!*cell, "{mode:?}: two keys at {},{}", p.col, r);
                        *cell = true;
                    }
                }
                assert!(taken.iter().all(|t| *t), "{mode:?}: a gap in the keypad");
            }
        }
    }
}

#[test]
fn keys_fill_their_area() {
    let l = layout(Mode::Standard, Options { second: false, hyperbolic: false, base: Base::Dec });
    let rects = place(&l, (10, 20, 403, 301), 4);
    let right = rects.iter().map(|r| r.0 + r.2).max().unwrap();
    let bottom = rects.iter().map(|r| r.1 + r.3).max().unwrap();
    assert_eq!((right, bottom), (10 + 403, 20 + 301));
    assert!(rects.iter().all(|r| r.2 >= 90 && r.3 >= 45));
    // Neighbours are a gap apart.
    assert_eq!(rects[1].0 - (rects[0].0 + rects[0].2), 4);
}
