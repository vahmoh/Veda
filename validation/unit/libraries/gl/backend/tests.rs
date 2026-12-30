// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gl::backend`.

use super::*;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

#[test]
fn identifiers_step_over_those_in_use() {
    let mut ids = BTreeMap::new();
    let mut next = 1;
    for _ in 0..3 {
        let id = unused_id(&ids, &mut next);
        ids.insert(id, ());
    }
    assert_eq!(ids.keys().copied().collect::<Vec<_>>(), [1, 2, 3]);
    // Wrapping around, the count skips 1 to 3, which live on.
    next = u32::MAX;
    assert_eq!(unused_id(&ids, &mut next), u32::MAX);
    assert_eq!(unused_id(&ids, &mut next), 4);
}

#[test]
fn blits_are_clipped_to_their_framebuffers() {
    let clip = |s: [i32; 2], d: [i32; 2], src, dst| clip_blit_axis(s, d, src, dst);
    // Inside: as they are, whichever end comes first.
    assert_eq!(clip([0, 8], [16, 0], 8, 16), Some(([0, 8], [16, 0])));
    // Unscaled, to the pixel.
    assert_eq!(clip([-2, 6], [0, 8], 8, 8), Some(([0, 6], [2, 8])));
    assert_eq!(clip([0, 9], [0, 9], 8, 8), Some(([0, 8], [0, 8])));
    assert_eq!(clip([0, 8], [12, 4], 8, 10), Some(([8, 2], [4, 10])));
    assert_eq!(clip([i32::MIN, i32::MAX], [i32::MIN, i32::MAX], 8, 4), Some(([0, 4], [0, 4])));
    // Twice as large.
    assert_eq!(clip([0, 8], [-4, 12], 8, 8), Some(([2, 6], [0, 8])));
    // Nothing of one lies in its framebuffer, or nothing of both at once.
    assert_eq!(clip([8, 12], [0, 4], 8, 8), None);
    assert_eq!(clip([0, 8], [-8, 0], 8, 8), None);
    assert_eq!(clip([-8, 8], [0, 16], 8, 8), None);
    assert_eq!(clip([4, 4], [-3, 5], 8, 8), None);
    // One pixel over everything there is.
    assert_eq!(clip([0, 4], [i32::MIN, i32::MAX], 4, 4), Some(([2, 3], [0, 4])));
    assert_eq!(clip([8, 2], [i32::MAX, i32::MIN], 8, 33), Some(([5, 6], [0, 33])));
    assert_eq!(clip([0, 51], [0, 14], 50, 14), Some(([0, 50], [0, 14])));
}

#[test]
fn clipped_blits_write_what_whole_ones_would() {
    let mut state = 7u64;
    let mut random = |n: u32| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as u32 % n
    };
    // The place of the source that the pixel of the destination shows.
    let shown = |pixel: u32, s: [i32; 2], d: [i32; 2]| {
        let [s0, s1, d0, d1] = [s[0], s[1], d[0], d[1]].map(f64::from);
        let at = f64::from(pixel) + 0.5;
        (at > d0.min(d1) && at < d0.max(d1) && s0 != s1).then_some(s0 + (at - d0) * (s1 - s0) / (d1 - d0))
    };
    for _ in 0..200_000 {
        let (src, dst) = (1 + random(12), 1 + random(12));
        let mut end = |size: u32| random(3 * size + 8) as i32 - size as i32 - 4;
        let (s, d) = ([end(src), end(src)], [end(dst), end(dst)]);
        let what = std::format!("{s:?} of {src} to {d:?} of {dst}");
        let clipped = clip_blit_axis(s, d, src, dst);
        for (ends, size) in clipped.iter().flat_map(|&(s, d)| [(s, src), (d, dst)]) {
            assert!(ends.iter().all(|&v| (0..=size as i32).contains(&v)), "{what}: {clipped:?}");
        }
        // To half a pixel, of the source or of the destination, whichever
        // is larger (or to one, where less than one of the source is
        // magnified); exactly, where nothing is scaled.
        let scale = f64::from(s[1].abs_diff(s[0])) / f64::from(d[1].abs_diff(d[0]).max(1));
        let near = if scale == 1.0 { 0.0 } else { (scale / 2.0).max(1.0) };
        for x in 0..dst {
            let whole = shown(x, s, d).filter(|&at| at >= 0.0 && at < f64::from(src));
            let part = clipped.and_then(|(s, d)| shown(x, s, d));
            let same = match (whole, part) {
                (Some(a), Some(b)) => (a - b).abs() <= near,
                (None, None) => true,
                _ => false,
            };
            assert!(same, "{what}, clipped to {clipped:?}: pixel {x} shows {part:?}, not {whole:?}");
        }
    }
}

#[test]
fn transfers_span_their_rows_and_images() {
    let r = Region::new(0, 0, 0, 3, 2, 2);
    // Rows of 12 bytes 16 apart, images 40 apart: the last row ends at
    // 40 + 16 + 12.
    assert_eq!(transfer_bytes(&r, 4, 16, 40), Some(68));
    // Rows closer than they are long, images closer than their rows.
    assert_eq!(transfer_bytes(&r, 4, 8, 40), None);
    assert_eq!(transfer_bytes(&r, 4, 16, 20), None);
    assert_eq!(transfer_bytes(&Region::bytes(5, 9), 1, 9, 9), Some(9));
    assert_eq!(transfer_bytes(&Region::new(0, 0, 0, 0, 4, 4), 4, 0, 0), Some(0));
    assert_eq!(transfer_bytes(&Region::new(0, 0, 0, u32::MAX, u32::MAX, 3), 16, usize::MAX, usize::MAX), None);
}
