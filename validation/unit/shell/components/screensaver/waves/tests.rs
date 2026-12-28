// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `screensaver::waves`.

use super::*;

#[test]
fn the_layers_stay_in_their_order_and_on_the_screen() {
    let waves = Waves::new(1280, 800, 9);
    for i in 0..400 {
        let t = i as f64 * 9.7;
        let phases: [[f32; 3]; LAYERS] =
            core::array::from_fn(|k| core::array::from_fn(|j| phase(t, waves.layers[k].waves[j].3)));
        for x in 0..64 {
            let u = x as f32 / 63.0;
            let edges: [f32; LAYERS] = core::array::from_fn(|k| waves.layers[k].edge(u, 800.0, &phases[k]));
            assert!(edges.iter().all(|&e| e > 0.0 && e < 800.0), "{edges:?}");
            // A layer may swell over the one behind, never far.
            assert!(edges.windows(2).all(|p| p[1] > p[0] - 0.12 * 800.0), "{edges:?}");
        }
    }
}
