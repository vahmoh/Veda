// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::synth::voice`.

use super::*;

/// Pitch by autocorrelation (with parabolic refinement) of the left
/// channel after the attack.
fn freq_of(buf: &[f32], sr: f32) -> f32 {
    let l: Vec<f32> = buf.chunks(2).map(|f| f[0]).collect();
    let s = &l[l.len() / 4..l.len() / 4 + 4096];
    let ac = |lag: usize| -> f32 { s[..s.len() - lag].iter().zip(&s[lag..]).map(|(a, b)| a * b).sum() };
    let (lo, hi) = ((sr / 1000.0) as usize, (sr / 60.0) as usize);
    let best = (lo..hi).max_by(|&a, &b| ac(a).partial_cmp(&ac(b)).unwrap()).unwrap();
    let (a, b, c) = (ac(best - 1), ac(best), ac(best + 1));
    let p = 0.5 * (a - c) / (a - 2.0 * b + c);
    sr / (best as f32 + p)
}

#[test]
fn instruments_play_in_tune() {
    let sr = 44_100.0;
    let a = Analog::new(Wave::Saw, Adsr::new(0.01, 0.1, 0.8, 0.1));
    let f = freq_of(&a.render(57.0, 1.0, 1.0, sr, 1), sr);
    assert!((f - 220.0).abs() < 3.0, "analog {f}");
    let fm = Fm {
        ratio: 1.0,
        index: 1.0,
        index_decay: 0.5,
        index_sustain: 0.2,
        tine_ratio: 14.0,
        tine: 0.0,
        amp: Adsr::new(0.002, 1.0, 0.5, 0.3),
        vel_index: 0.0,
        detune: 0.0,
        tremolo: (0.0, 0.0),
        gain: 1.0,
    };
    let f = freq_of(&fm.render(57.0, 1.0, 1.0, sr, 1), sr);
    assert!((f - 220.0).abs() < 3.0, "fm {f}");
    let p = Pluck { brightness: 0.5, sustain: 2.0, release: 0.2, gain: 1.0, width: 0.0 };
    let f = freq_of(&p.render(57.0, 1.0, 1.0, sr, 1), sr);
    assert!((f - 220.0).abs() < 4.0, "pluck {f}");
}

#[test]
fn notes_end_after_release() {
    let sr = 44_100.0;
    let a = Analog::new(Wave::Square, Adsr::new(0.01, 0.1, 0.8, 0.2));
    let buf = a.render(60.0, 0.8, 0.5, sr, 3);
    let frames = buf.len() / 2;
    assert!(frames < (sr * 1.0) as usize);
    let tail = &buf[buf.len() - 200..];
    assert!(tail.iter().all(|v| v.abs() < 0.01));
}
