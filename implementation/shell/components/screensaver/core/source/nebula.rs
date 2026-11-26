// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Nebula: clouds of glowing gas in deep space, as the wallpaper has them,
//! turning slowly about the middle of the screen and changing shape as
//! they go, in front of stars that drift at their own depths.
//!
//! The gas is noise bent by noise (domain warping, Iñigo Quilez's): its
//! density at a point is the sum of a few octaves of noise taken at a
//! point pushed aside by two more sums, which drift with time, so that
//! wisps form, stretch and fold rather than slide. Filaments are where the
//! density crosses a level (its creases); density and filaments are
//! coloured from deep blue through violet to rose, brightest at the core.
//! All of it is soft, in the coarse [`Field`].

use gfx::Canvas;

use crate::field::{Field, Rgb, Slow, add, expose, fast_exp, hex, mix, smoothstep};
use crate::noise::{Rng, fbm2, ridged2};
use crate::stars::Stars;
use crate::{Saver, drift, phase};

/// Deep space, behind it all.
const SPACE: Rgb = hex(0x04050C);

/// The field's scale: clouds.
const SCALE: usize = 6;
/// How much of the screen's height one unit of the noise spans.
const ZOOM: f32 = 0.55;

/// The screensaver (see the module's comment).
pub struct Nebula {
    w: i32,
    h: i32,
    field: Field,
    /// The gas changes slowly: worked out twice a second.
    slow: Slow,
    near: Stars,
    far: Stars,
    seed: u32,
    /// Where the band of gas lies across the screen (its centre's height,
    /// and its tilt), and how fast it all turns (radians a second).
    band: (f32, f32),
    turn: f64,
    /// Where its brightest part is (fractions of the screen).
    core: (f32, f32),
}

impl Nebula {
    pub fn new(w: i32, h: i32, seed: u64) -> Nebula {
        let mut rng = Rng::new(seed ^ 0x4EB0);
        let far = Stars::new(Stars::count_for(w, h, 1800.0), seed ^ 0xFA4, |_, _| 0.85);
        let near = Stars::new(Stars::count_for(w, h, 120.0), seed ^ 0x4EA4, |_, _| 1.0);
        let band = (rng.range(0.42, 0.58), rng.range(-0.35, 0.35));
        let core_x = rng.range(0.4, 0.62);
        Nebula {
            w,
            h,
            field: Field::new(w, h, crate::field::scale_for(h, SCALE)),
            slow: Slow::new(0.5),
            near,
            far,
            seed: rng.next_u32(),
            band,
            turn: rng.range(0.004, 0.007) as f64 * if rng.f32() < 0.5 { -1.0 } else { 1.0 },
            // On the band.
            core: (core_x, band.0 + band.1 * (core_x - 0.5)),
        }
    }
}

impl Saver for Nebula {
    fn draw(&mut self, canvas: &mut Canvas, t: f64) {
        let (w, h) = (self.w as f32, self.h as f32);
        let (cx, cy) = (w / 2.0, h / 2.0);
        let (seed, turn) = (self.seed, self.turn);
        let (band_y, tilt) = self.band;
        let (core_x, core_y) = self.core;
        let unit = 1.0 / (h * ZOOM);
        self.field.paint_slowly(&mut self.slow, t, |x, y, s| {
            let (u, v) = (x / w, y / h);
            // The cloud lies along a sweeping band; elsewhere space stays
            // dark, and there is nothing to work out.
            let centre = band_y + tilt * (u - 0.5) + 0.06 * libm::sinf(u * 4.0 + band_y * 9.0);
            let off = (v - centre) / 0.26;
            let band = fast_exp(-off * off);
            if band < 0.015 {
                return SPACE;
            }
            // The point, turned about the middle of the screen, and bent by
            // noise that drifts.
            let angle = phase(s, turn);
            let (sin, cos) = (libm::sinf(angle), libm::cosf(angle));
            let flow = drift(s, 0.012, 1024.0);
            let (dx, dy) = ((x - cx) * unit, (y - cy) * unit);
            let (px, py) = (dx * cos - dy * sin, dx * sin + dy * cos);
            let wx = fbm2(px + 1.3 + flow, py + 7.1, 3, seed);
            let wy = fbm2(px + 8.2, py + 2.4 - flow * 0.7, 3, seed ^ 0x51);
            let (qx, qy) = (px + 0.9 * wx, py + 0.9 * wy);
            let gas = fbm2(qx, qy, 5, seed ^ 0xA7) * 0.5 + 0.5;
            // A brighter core, off the middle, as the wallpaper's.
            let (kx, ky) = ((u - core_x) * w / h, v - core_y);
            let core = fast_exp(-(kx * kx + ky * ky) / 0.05);
            let density = (smoothstep(0.34, 0.85, gas) * band + 0.6 * core * gas).min(1.0);
            let f = ridged2(qx * 2.2, qy * 2.2, 4, seed ^ 0x3F);
            let filaments = f * f * f * f * f * band * 0.9;
            // Teal-blue on the outside, magenta and warm pink inside.
            let hue = (fbm2(px * 0.7 + 3.0, py * 0.7, 2, seed ^ 0xC1) * 0.9 + 0.5).clamp(0.0, 1.0);
            let outer = mix(hex(0x2052D6), hex(0x16C2D9), hue);
            let inner = mix(hex(0xC72A9A), hex(0xFF5C86), hue);
            let mut c = mix(outer, inner, smoothstep(0.25, 0.75, density));
            let k = density * libm::sqrtf(density) * 1.9;
            c = [c[0] * k, c[1] * k, c[2] * k];
            c = add(c, mix(hex(0xFFB8D0), hex(0xA8E8FF), hue), filaments);
            c = add(c, hex(0xFFE4D0), core * density * 0.8);
            // Its own glow around it, soft (in place of a blur).
            c = add(c, outer, band * gas * 0.07);
            // Dark dust lanes across the brighter parts.
            let dust = smoothstep(0.52, 0.8, fbm2(qx * 1.7 + 4.0, qy * 1.7, 4, seed ^ 0x77) * 0.5 + 0.5);
            let clear = 1.0 - 0.85 * dust * band;
            let lit = expose([c[0] * clear, c[1] * clear, c[2] * clear], 1.5);
            [SPACE[0] + lit[0], SPACE[1] + lit[1], SPACE[2] + lit[2]]
        });
        self.field.draw(canvas);
        // Stars: the far ones turn with the sky, the near ones drift past.
        let angle = phase(t, self.turn);
        let (sx, sy) = (libm::sinf(angle * 0.5) * h * 0.04, libm::cosf(angle * 0.5) * h * 0.04);
        self.far.draw(canvas, t as f32, 0.75, (sx, sy), |_, _| 1.0);
        let pass = drift(t, 2.2, (w * 64.0) as f64);
        self.near.draw(canvas, t as f32, 1.0, (pass, pass * 0.18 + sy * 2.0), |_, _| 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gas_turns_slowly() {
        let n = Nebula::new(640, 400, 1);
        // Less than a turn an hour, more than a twentieth.
        let per_hour = n.turn.abs() * 3600.0;
        assert!(per_hour > core::f64::consts::TAU / 20.0 && per_hour < core::f64::consts::TAU * 8.0);
    }
}
