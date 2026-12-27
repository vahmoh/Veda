// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `assetgen::noise`.

use super::*;

#[test]
fn noise_is_bounded_and_deterministic() {
    let mut lo = f32::MAX;
    let mut hi = f32::MIN;
    for i in 0..10_000 {
        let (x, y) = (i as f32 * 0.137, i as f32 * 0.071 + 3.0);
        let n = noise(x, y, 7);
        lo = lo.min(n);
        hi = hi.max(n);
        assert_eq!(n, noise(x, y, 7));
    }
    assert!(lo > -1.2 && hi < 1.2 && hi - lo > 1.0, "{lo} {hi}");
    let r = ridged(1.3, 2.7, 5, 1);
    assert!((0.0..=1.0).contains(&r));
}
