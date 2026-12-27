// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `musicgen::dsl`.

use super::*;
use audio::synth::{Kit, Part};

#[test]
fn patterns_and_melodies() {
    let mut p = Part::new("t", Box::new(Kit::default()));
    let mut h = Humanize::none();
    drums(&mut p, key::KICK, "x...x...x...x...", 0.0, 2, 0.0, &mut h);
    assert_eq!(p.notes.len(), 8);
    assert_eq!(p.notes[1].start, 1.0);
    let end = melody(&mut p, 0.0, "C4/1 -/0.5 E4/0.5! G4/2~", 0.8, &mut h);
    assert_eq!(end, 4.0);
    assert_eq!(transpose("C4/1 F#4/0.5! -/1", 12), "C5/1 F#5/0.5! -/1");
    assert_eq!(transpose("B4/1", 1), "C5/1");
}
