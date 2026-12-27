// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::synth::theory`.

use super::*;

#[test]
fn names_and_chords() {
    assert_eq!(note("C4"), Some(60.0));
    assert_eq!(note("A4"), Some(69.0));
    assert_eq!(note("F#3"), Some(54.0));
    assert_eq!(note("Bb2"), Some(46.0));
    assert_eq!(note("C-1"), Some(0.0));
    assert!((mtof(69.0) - 440.0).abs() < 1e-3);
    assert!((mtof(57.0) - 220.0).abs() < 1e-3);
    assert_eq!(chord("Am7", 3), alloc::vec![57.0, 60.0, 64.0, 67.0]);
    assert_eq!(chord("F#m", 3), alloc::vec![54.0, 57.0, 61.0]);
    assert_eq!(root("Bbmaj7", 2), 46.0);
    let v = voiced("C", 62.0);
    assert!(v.iter().all(|&n| (56.0..=68.0).contains(&n)), "{v:?}");
}
