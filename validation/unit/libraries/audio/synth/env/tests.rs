// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::synth::env`.

use super::*;

#[test]
fn adsr_shape() {
    let sr = 1000.0;
    let mut e = Env::new(Adsr::new(0.01, 0.1, 0.5, 0.2), sr);
    let v: alloc::vec::Vec<f32> = (0..200).map(|_| e.tick()).collect();
    assert!((v[9] - 1.0).abs() < 0.05);
    assert!((v[150] - 0.5).abs() < 0.01);
    e.release();
    let mut n = 0;
    while !e.done() && n < 10_000 {
        e.tick();
        n += 1;
    }
    assert!((150..260).contains(&n), "release took {n} samples");
}
