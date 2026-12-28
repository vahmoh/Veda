// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::synth::osc`.

use super::*;

#[test]
fn table_entries_are_the_sine() {
    for (i, &v) in SINE.iter().enumerate() {
        let want = libm::sin(i as f64 * core::f64::consts::TAU / TABLE as f64) as f32;
        assert!((v - want).abs() <= 1e-7, "entry {i}: {v} vs {want}");
    }
}

#[test]
fn table_sine_is_accurate() {
    for i in 0..1000 {
        let p = i as f32 / 997.0 - 0.3;
        let want = (p * core::f32::consts::TAU).sin();
        assert!((sin_turns(p) - want).abs() < 2e-5, "{p}");
    }
}

#[test]
fn waves_are_bounded_and_centred() {
    for wave in [Wave::Sine, Wave::Saw, Wave::Square, Wave::Pulse(0.25), Wave::Triangle, Wave::ChipTriangle] {
        let mut o = Osc::new(wave, 0.0, 1);
        let n = 44_100;
        let (mut sum, mut peak) = (0f64, 0f32);
        for _ in 0..n {
            let v = o.next(220.0 / 44_100.0);
            sum += v as f64;
            peak = peak.max(v.abs());
        }
        assert!(peak <= 1.3, "{wave:?} peak {peak}");
        let mean = sum / n as f64;
        let tol = if matches!(wave, Wave::Pulse(_)) { 0.6 } else { 0.08 };
        assert!(mean.abs() < tol, "{wave:?} mean {mean}");
    }
}
