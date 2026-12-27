// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::synth::seq`.

use super::*;
use crate::synth::env::Adsr;
use crate::synth::osc::Wave;
use crate::synth::voice::Analog;

#[test]
fn automation_interpolates() {
    let p = [(0.0, 100.0), (4.0, 500.0)];
    assert_eq!(automation(&p, -1.0), 100.0);
    assert_eq!(automation(&p, 2.0), 300.0);
    assert_eq!(automation(&p, 9.0), 500.0);
}

#[test]
fn a_tiny_song_renders_without_clipping() {
    let mut song = Song::new(120.0, 22_050.0, 8.0);
    song.tail = 0.5;
    let mut p = Part::new("lead", Box::new(Analog::new(Wave::Saw, Adsr::new(0.01, 0.2, 0.6, 0.2))));
    for i in 0..8 {
        p.note(i as f64, 0.9, 60.0 + (i % 4) as f32 * 3.0, 0.9);
    }
    p.gain = 3.0;
    p.reverb = 0.3;
    p.delay = 0.2;
    song.parts.push(p);
    let (out, stats) = render(&song);
    assert_eq!(out.len(), (song.duration() * 22_050.0) as usize * 2);
    assert!(stats.peak_db <= -0.99 && stats.peak_db > -6.0, "{stats:?}");
    assert!(out.iter().all(|v| v.is_finite()));
}
