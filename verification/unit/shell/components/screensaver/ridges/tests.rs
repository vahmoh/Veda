// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `screensaver::ridges`.

use super::*;

#[test]
fn far_ridges_stand_behind_near_ones_and_pass_slower() {
    let r = Ridges::new(1280, 800, 5);
    for pair in r.ridges.windows(2) {
        assert!(pair[0].base < pair[1].base);
        assert!(pair[0].pace < pair[1].pace);
    }
    // Every ridge stays between the sky and the bottom of the screen.
    for ridge in &r.ridges {
        for i in 0..2000 {
            let top = ridge.top(i as f32 * 0.37, 800.0, 0.5);
            assert!(top > 800.0 * 0.2 && top < 800.0, "{top}");
        }
    }
}

#[test]
fn the_sky_brightens_towards_the_horizon() {
    let luma = |c: Rgb| c[0] + c[1] + c[2];
    assert!(luma(sky(0.0)) < luma(sky(0.3)) && luma(sky(0.3)) < luma(sky(0.55)));
}
