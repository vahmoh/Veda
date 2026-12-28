// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `screensaver::halo`.

use super::*;

#[test]
fn the_figure_turns_into_the_ring_and_back() {
    assert_eq!(figure(0.0), 0.0);
    assert_eq!(figure(COIL_S + TURN_S + 1.0), 1.0);
    let mid = figure(COIL_S + TURN_S / 2.0);
    assert!(mid > 0.2 && mid < 0.8);
    // It ends turning back into the coil.
    assert!(figure(CYCLE_S - 0.1) < 0.01);
    assert_eq!(figure(CYCLE_S), 0.0);
    // Round again, as at first.
    assert_eq!(figure(CYCLE_S * 1000.0 + COIL_S + TURN_S + 1.0), 1.0);
}

#[test]
fn the_figure_stays_on_the_screen() {
    let halo = Halo::new(1280, 800, 3);
    for i in 0..5000 {
        let (x, y) = halo.centre(i as f64 * 7.3);
        let r = 800.0 * 0.12 * 1.5;
        assert!(x > r && x < 1280.0 - r && y > r && y < 800.0 - r, "{i}: {x} {y}");
    }
}
