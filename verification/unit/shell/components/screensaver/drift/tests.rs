// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `screensaver::drift`.

use super::*;

#[test]
fn a_light_is_flat_with_a_brighter_rim_and_a_soft_edge() {
    let t = table(0.2);
    assert!(t[TABLE] == 0);
    let rim = t[(TABLE as f32 * 0.85 * 0.85) as usize];
    assert!(rim > t[0], "{rim} {}", t[0]);
    // Softer: dimmer towards the edge.
    let soft = table(0.85);
    assert!(soft[(TABLE as f32 * 0.8 * 0.8) as usize] < t[(TABLE as f32 * 0.8 * 0.8) as usize]);
}
