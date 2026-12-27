// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `screensaver::noise`.

use super::*;

#[test]
fn the_gradients_go_round_the_circle() {
    for (i, &(c, s)) in GRADIENTS.iter().enumerate() {
        let a = i as f32 * TAU / 16.0;
        assert!((c - libm::cosf(a)).abs() < 1e-5 && (s - libm::sinf(a)).abs() < 1e-5, "{i}");
    }
}

#[test]
fn noise_is_smooth_bounded_and_repeats() {
    let mut prev = noise2(0.0, 0.3, 7);
    for i in 1..4000 {
        let x = i as f32 * 0.01;
        let n = noise2(x, 0.3, 7);
        assert!(n.abs() < 1.0, "{x}: {n}");
        // A hundredth of a unit moves it little.
        assert!((n - prev).abs() < 0.05, "{x}");
        prev = n;
        assert_eq!(n, noise2(x, 0.3, 7));
        assert!(noise1(x, 3).abs() < 1.0);
        assert!(fbm2(x, -x, 5, 9).abs() <= 1.5);
        assert!(fbm1(x, 5, 9).abs() <= 1.5);
    }
    // Zero on the lattice, and not elsewhere.
    assert_eq!(noise2(3.0, -2.0, 1), 0.0);
    assert!((0..100).map(|i| noise2(i as f32 * 0.37 + 0.1, 0.5, 1).abs()).sum::<f32>() > 1.0);
    // Another seed, another field.
    assert_ne!(noise2(0.5, 0.5, 1), noise2(0.5, 0.5, 2));
}

#[test]
fn floor_is_the_floor() {
    for x in [-2.5f32, -2.0, -0.1, 0.0, 0.1, 1.0, 1.9, 1e6] {
        assert_eq!(floor(x), libm::floorf(x) as i32, "{x}");
    }
}

#[test]
fn the_generator_spreads_evenly() {
    let mut r = Rng::new(0);
    let mut counts = [0u32; 10];
    for _ in 0..10_000 {
        let v = r.f32();
        assert!((0.0..1.0).contains(&v));
        counts[(v * 10.0) as usize] += 1;
    }
    assert!(counts.iter().all(|&c| (800..1200).contains(&c)), "{counts:?}");
    assert!((0..1000).all(|_| r.below(7) < 7));
}
