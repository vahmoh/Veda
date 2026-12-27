// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::synth::filter`.

use super::*;

fn gain_at(f: &mut dyn FnMut(f32) -> f32, freq: f32, sr: f32) -> f32 {
    let mut peak = 0.0f32;
    for i in 0..(sr as usize) {
        let y = f((i as f32 * freq / sr * core::f32::consts::TAU).sin());
        if i > sr as usize / 2 {
            peak = peak.max(y.abs());
        }
    }
    peak
}

#[test]
fn svf_responses() {
    let sr = 44_100.0;
    let mut lp = Svf::new(Mode::LowPass);
    lp.set(1000.0, 0.707, sr);
    assert!(gain_at(&mut |x| lp.process(x), 100.0, sr) > 0.95);
    let mut lp = Svf::new(Mode::LowPass);
    lp.set(1000.0, 0.707, sr);
    assert!(gain_at(&mut |x| lp.process(x), 10_000.0, sr) < 0.02);
    let mut hp = Svf::new(Mode::HighPass);
    hp.set(1000.0, 0.707, sr);
    assert!(gain_at(&mut |x| hp.process(x), 100.0, sr) < 0.02);
}

#[test]
fn biquad_shelves() {
    let sr = 44_100.0;
    let mut b = Biquad::new(BiquadKind::LowShelf(6.0), 200.0, 0.707, sr);
    let low = gain_at(&mut |x| b.process(x), 50.0, sr);
    assert!((low - 2.0).abs() < 0.1, "{low}");
    let mut b = Biquad::new(BiquadKind::HighPass, 30.0, 0.707, sr);
    assert!(gain_at(&mut |x| b.process(x), 1000.0, sr) > 0.99);
}
