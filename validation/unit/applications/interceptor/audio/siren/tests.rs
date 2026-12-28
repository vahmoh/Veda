// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::audio::siren`.

use super::*;

#[test]
fn a_wail_sweeps_its_range() {
    let (lo, hi) = (0..1000)
        .map(|i| Wail::Wail.pitch(i as f32 / 1000.0))
        .fold((f32::MAX, 0.0f32), |(a, b), f| (a.min(f), b.max(f)));
    assert!((630.0..660.0).contains(&lo) && (1450.0..1500.0).contains(&hi), "{lo}..{hi}");
    // Continuous across the pattern's end.
    assert!((Wail::Wail.pitch(0.0) - Wail::Wail.pitch(0.9999)).abs() < 2.0);
    assert!((Wail::Yelp.pitch(0.0) - Wail::Yelp.pitch(0.9999)).abs() < 2.0);
}
