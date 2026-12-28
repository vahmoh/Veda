// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `media_decoder::picture`.

extern crate std;

use super::*;
use alloc::vec;
use alloc::vec::Vec;

/// The picture rotated a quarter turn clockwise, written the plain way.
fn quarter(p: &[u32], w: usize, h: usize) -> Vec<u32> {
    let mut out = vec![0; w * h];
    for y in 0..h {
        for x in 0..w {
            // Source (x, y) lands at (h - 1 - y, x) in an h-wide picture.
            out[x * h + (h - 1 - y)] = p[y * w + x];
        }
    }
    out
}

fn mirror(p: &[u32], w: usize, h: usize) -> Vec<u32> {
    (0..h).flat_map(|y| (0..w).rev().map(move |x| (y, x))).map(|(y, x)| p[y * w + x]).collect()
}

#[test]
fn every_orientation_matches_turning_by_hand() {
    for (w, h) in [(3usize, 2usize), (1, 5), (37, 70), (64, 33)] {
        let src: Vec<u32> = (0..(w * h) as u32).collect();
        for rotation in [0, 90, 180, 270] {
            for mirrored in [false, true] {
                let o = Orientation::new(rotation, mirrored);
                let (mut want, mut ww, mut wh) = (src.clone(), w, h);
                for _ in 0..rotation / 90 {
                    want = quarter(&want, ww, wh);
                    (ww, wh) = (wh, ww);
                }
                if mirrored {
                    want = mirror(&want, ww, wh);
                }
                // A wider destination: rows `ww + 3` apart.
                let mut got = vec![u32::MAX; (ww + 3) * wh];
                // SAFETY: `got` holds `wh` rows of `ww + 3`.
                unsafe { turn(&src, w, h, w, got.as_mut_ptr(), ww + 3, o) };
                let got: Vec<u32> = (0..wh).flat_map(|y| got[y * (ww + 3)..y * (ww + 3) + ww].to_vec()).collect();
                assert_eq!(got, want, "{w}x{h} turned {rotation}, mirrored {mirrored}");
            }
        }
    }
}

#[test]
fn sizes_and_odd_angles() {
    let o = Orientation::new(90, false);
    assert!(o.swaps() && !o.is_upright());
    assert_eq!(o.source_size(1080, 1920), (1920, 1080));
    assert_eq!(Orientation::new(45, false), Orientation::default());
    // A source too short for its size is left alone.
    let mut dst = [7u32; 4];
    // SAFETY: `dst` holds the 2 x 2 upright picture.
    unsafe { turn(&[1, 2, 3], 2, 2, 2, dst.as_mut_ptr(), 2, o) };
    assert_eq!(dst, [7; 4]);
}
