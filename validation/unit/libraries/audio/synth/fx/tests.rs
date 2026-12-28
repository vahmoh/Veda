// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::synth::fx`.

use super::*;

#[test]
fn limiter_never_exceeds_the_ceiling() {
    let mut lim = Limiter::new(-1.0, 3.0, 80.0, 44_100.0);
    let ceiling = Float::powf(10.0f32, -1.0 / 20.0);
    let mut max = 0.0f32;
    for i in 0..44_100 {
        let x = 1.8 * (i as f32 * 0.05).sin() * if i % 5000 < 100 { 1.5 } else { 0.5 };
        let (l, r) = lim.process(x, -x);
        max = max.max(l.abs()).max(r.abs());
    }
    assert!(max <= ceiling + 1e-6, "{max}");
    assert!(max > ceiling * 0.9);
}

#[test]
fn reverb_tail_decays() {
    let mut rv = Reverb::new(0.6, 0.5, 1.0, 0.01, 44_100.0);
    let mut energy_early = 0.0;
    let mut energy_late = 0.0;
    for i in 0..(44_100 * 4) {
        let x = if i == 0 { 1.0 } else { 0.0 };
        let (l, r) = rv.process(x, x);
        if (2_000..20_000).contains(&i) {
            energy_early += l * l + r * r;
        }
        if i > 44_100 * 3 {
            energy_late += l * l + r * r;
        }
    }
    assert!(energy_early > 0.0 && energy_late < energy_early * 0.01);
}

#[test]
fn compressor_reduces_loud_signals() {
    let mut c = Compressor::new(-20.0, 4.0, 5.0, 100.0, 44_100.0);
    let mut g = 1.0;
    for _ in 0..10_000 {
        g = c.gain(1.0);
    }
    // 20 dB over the threshold at 4:1 -> 15 dB of reduction.
    let db = 20.0 * g.log10();
    assert!((db + 15.0).abs() < 0.5, "{db}");
}
