// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videogen::aurora`.

use super::*;

#[test]
fn the_pan_eases_from_start_to_end() {
    assert_eq!(pan(0.0), 0.0);
    assert!((pan(SECONDS as f32) - PAN).abs() < 1e-3);
    let mut last = 0.0;
    for f in 1..=FRAMES {
        let p = pan(f as f32 / FPS as f32);
        assert!(p > last && p - last < 2.5, "frame {f}");
        last = p;
    }
}

#[test]
fn the_soundtrack_is_16_seconds_and_fades() {
    let pcm = sound();
    assert_eq!(pcm.len(), 2 * 16 * 48_000);
    let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap();
    assert!(peak > 3000, "audible: {peak}");
    assert!(pcm[..200].iter().all(|&s| s.unsigned_abs() < 50), "fades in");
    assert!(pcm[pcm.len() - 200..].iter().all(|&s| s.unsigned_abs() < 50), "fades out");
}
