// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gl::present`.

use super::*;
use alloc::vec;

#[test]
fn windows_whose_rows_overlap_or_overrun_are_refused() {
    let mut px = vec![0u32; 12];
    assert!(Present::new(&mut px, 4, 4, 3, true).is_some());
    assert!(Present::new(&mut px, 5, 2, 3, true).is_some());
    // Rows closer than the window is wide would overlap.
    assert!(Present::new(&mut px, 3, 4, 3, true).is_none());
    // The last row would end past the pixels.
    assert!(Present::new(&mut px, 4, 4, 4, true).is_none());
    assert!(Present::new(&mut px, usize::MAX, 1, 3, true).is_none());
    // An empty window has no rows to fit.
    assert!(Present::new(&mut px, 0, 0, 0, true).is_some());
    assert!(Present::new(&mut [], 7, 7, 0, true).is_some());
}

#[test]
fn scales_up_and_copies() {
    let src = [0xFF00_0000, 0xFFFF_FFFF];
    let mut px = vec![0u32; 4];
    let mut dst = Present::new(&mut px, 4, 4, 1, true).unwrap();
    scale(&src, 2, 1, &mut dst, 0..1);
    // Ends clamp, the middle blends.
    assert_eq!(px[0], 0xFF00_0000);
    assert_eq!(px[3], 0xFFFF_FFFF);
    assert!(px[1] & 0xFF > 0x30 && px[1] & 0xFF < 0x50, "{:#x}", px[1]);
    let mut same = vec![0u32; 2];
    let mut dst = Present::new(&mut same, 2, 2, 1, true).unwrap();
    scale(&src, 2, 1, &mut dst, 0..1);
    assert_eq!(same, src);
}
