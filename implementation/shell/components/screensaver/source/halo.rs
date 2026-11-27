// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Halo: the system's figure in the night. OS1's coil, from "Her", spins
//! slowly on the startup splash's dark gradient, turns to face the viewer
//! and becomes the ring, which breathes in a soft light a while, then turns
//! away into the coil again.
//!
//! The figure is the agent's (`shell_common::presence`), drawn as the
//! desktop draws it waking, but slower, and it drifts across the screen on
//! a long, slow path, so that it never rests on the same pixels. The
//! gradient and the light around the figure are soft, in the coarse
//! [`Field`]; a few faint stars give the night depth.

use core::f32::consts::PI;

use gfx::{Canvas, Color};
use shell_common::presence;

use crate::field::{Field, Rgb, hex, mix, smoothstep};
use crate::noise::Rng;
use crate::stars::Stars;
use crate::{Saver, phase};

/// The field's scale: a gradient and a glow.
const SCALE: usize = 8;
/// The cycle: the coil this long, turning into the ring this long, the
/// ring, and turning back (seconds).
const COIL_S: f64 = 15.0;
const TURN_S: f64 = 4.5;
const RING_S: f64 = 14.0;
const CYCLE_S: f64 = COIL_S + TURN_S + RING_S + TURN_S;
/// How fast the coil spins about its length (radians a second): a third of
/// the desktop's, the agent thinking.
const SPIN: f32 = 0.7;
/// How much faster it spins as it turns to face the viewer.
const SPIN_EXTRA: f32 = 6.0;

/// The splash's gradient, top and bottom (`splash::TOP`, `splash::BOTTOM`).
const TOP: Rgb = hex(splash::TOP);
const BOTTOM: Rgb = hex(splash::BOTTOM);

fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// How far the figure is from the coil (0) to the ring (1) at `t`, and
/// whether it is turning back.
fn figure(t: f64) -> f32 {
    let s = crate::drift(t, 1.0, CYCLE_S) as f64;
    let v = if s < COIL_S {
        0.0
    } else if s < COIL_S + TURN_S {
        (s - COIL_S) / TURN_S
    } else if s < COIL_S + TURN_S + RING_S {
        1.0
    } else {
        1.0 - (s - COIL_S - TURN_S - RING_S) / TURN_S
    };
    ease(v as f32)
}

/// The screensaver (see the module's comment).
pub struct Halo {
    w: i32,
    h: i32,
    field: Field,
    stars: Stars,
    /// Where the figure's slow path starts.
    from: (f32, f32),
}

impl Halo {
    pub fn new(w: i32, h: i32, seed: u64) -> Halo {
        let mut rng = Rng::new(seed ^ 0x4A10);
        let count = Stars::count_for(w, h, 140.0);
        Halo {
            w,
            h,
            field: Field::new(w, h, crate::field::scale_for(h, SCALE)),
            stars: Stars::new(count, seed ^ 0xD057, |_, _| 0.8),
            from: (rng.range(0.0, 2.0 * PI), rng.range(0.0, 2.0 * PI)),
        }
    }

    /// Where the figure's centre is at `t`: a slow Lissajous path around
    /// the middle of the screen.
    fn centre(&self, t: f64) -> (f32, f32) {
        let (w, h) = (self.w as f32, self.h as f32);
        let x = 0.5 + 0.16 * libm::sinf(phase(t, 0.029) + self.from.0);
        let y = 0.48 + 0.12 * libm::sinf(phase(t, 0.021) + self.from.1);
        (x * w, y * h)
    }
}

impl Saver for Halo {
    fn draw(&mut self, canvas: &mut Canvas, t: f64) {
        let (w, h) = (self.w as f32, self.h as f32);
        let base = (h.min(w) * 0.12).max(4.0);
        let (cx, cy) = self.centre(t);
        let v = figure(t);
        // The ring breathes; its light swells with it.
        let breath = 0.5 + 0.5 * libm::sinf(phase(t, 0.9));
        let ring = ease((v - 0.85) / 0.15);
        let light = 0.13 + 0.07 * v + 0.12 * ring * breath;
        let spread = base * (2.3 + 0.5 * ring * breath);
        let glow_colour = mix(hex(0x2B3F9E), hex(0x5B3AA8), 0.5 + 0.5 * libm::sinf(phase(t, 0.05)));
        self.field.paint(
            |y| mix(TOP, BOTTOM, (y / h).clamp(0.0, 1.0)),
            |&row, x, y| {
                let (dx, dy) = ((x - cx) / spread, (y - cy) / spread);
                let d2 = dx * dx + dy * dy;
                let g = light / (1.0 + d2 * 1.8) * (1.0 - smoothstep(2.0, 9.0, d2));
                [row[0] + glow_colour[0] * g, row[1] + glow_colour[1] * g, row[2] + glow_colour[2] * g]
            },
        );
        self.field.draw(canvas);
        // Faint stars, drifting the other way from the figure.
        let drift = (-(cx - w / 2.0) * 0.15, -(cy - h / 2.0) * 0.15);
        self.stars.draw(canvas, t as f32, 0.55, drift, |_, _| 1.0);

        let white = |a: f32| Color::rgba(255, 255, 255, (a.clamp(0.0, 1.0) * 255.0) as u8);
        let width = (presence::RING_WIDTH * base).max(1.5);
        let small = base < 16.0;
        let ts = t as f32;
        let coil = 1.0 - ease((v - 0.8) / 0.12);
        if coil > 0.0 {
            let spin = phase(t, SPIN as f64) + SPIN_EXTRA * v * v * v;
            let turn = ease((v - 0.25) / 0.75);
            presence::coil(canvas, cx, cy, presence::coil_scale(base), spin, turn, coil, small);
        }
        if ring > 0.0 {
            let r = base * (0.9 + 0.1 * ring) * (0.985 + 0.015 * breath);
            presence::glow(canvas, cx, cy, r, width, base * (0.16 + 0.08 * breath), (0.05 + 0.09 * breath) * ring);
            let tremble = 0.06 + 0.1 * breath;
            presence::ring(canvas, cx, cy, r, width, tremble * ring, ts * 0.5, white(ring * 0.97));
        }
    }
}

#[cfg(test)]
mod tests {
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
}
