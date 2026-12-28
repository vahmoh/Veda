// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::synth::drums`.

use super::*;

#[test]
fn one_shots_are_finite_and_bounded() {
    let sr = 44_100.0;
    let all = [
        kick(Kick::DEEP, sr),
        kick(Kick::PUNCHY, sr),
        snare(190.0, 1.0, 0.2, sr),
        clap(sr),
        hat(0.05, 1.0, sr),
        hat(0.35, 1.0, sr),
        cymbal(1.5, sr),
        shaker(sr),
        rim(sr),
        tom(120.0, sr),
        chip_kick(sr),
        chip_noise(0.1, 0.5, false, sr),
        sweep(2.0, 300.0, 8000.0, true, sr),
        crackle(1.0, 1.0, 5, sr),
    ];
    for (i, s) in all.iter().enumerate() {
        assert!(!s.is_empty());
        let peak = s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak.is_finite() && peak > 0.01 && peak < 3.0, "sound {i}: peak {peak}");
    }
}
