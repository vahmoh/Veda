// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Drift: soft lights out of focus, rising slowly through the dark, as a
//! city's are seen through a lens at night: cyan, blue, violet, rose and a
//! few warm ones, the system's colours.
//!
//! The lights lie at three depths: far ones small and nearly sharp, near
//! ones large, faint and soft, and rising faster, so that the eye reads
//! depth into them. Each is a disc of light as a lens draws one (a flat
//! face, its rim a little brighter, its edge soft), added to what is under
//! it, so that where two overlap they brighten. A light rises, swaying, and
//! comes round again from below; its brightness breathes at a pace of its
//! own.
//!
//! The background is a gradient and two slow glows, worked out once and
//! kept; each frame copies it and adds the lights, a pixel at a time from
//! a table of the disc's light by the square of the distance from its
//! centre, with eight bits of fraction carried and dithered as the
//! [`Field`] is.

use alloc::vec::Vec;
use core::f32::consts::TAU;

use gfx::{Bitmap, Canvas};

use crate::field::{Field, Rgb, hex, mix, smoothstep, threshold};
use crate::noise::Rng;
use crate::{Saver, drift, phase};

/// How finely a disc's light is tabled, by the square of the distance
/// from its centre (as a fraction of its radius).
const TABLE: usize = 512;

/// A light.
#[derive(Debug, Clone, Copy)]
struct Light {
    /// Where it starts (fractions of the screen), its radius (of the
    /// screen's height), how fast it rises (screen heights a second).
    u: f32,
    v: f32,
    r: f32,
    rise: f64,
    /// How far it sways (of the screen's height), how fast (radians a
    /// second), from where.
    sway: f32,
    sway_rate: f64,
    sway_from: f32,
    colour: Rgb,
    /// How bright, and how its brightness breathes (radians a second, from
    /// where).
    bright: f32,
    breathe: f64,
    breathe_from: f32,
    /// How soft its edge is (0 sharp, 1 all soft): far ones are nearly in
    /// focus.
    soft: f32,
}

/// The screensaver (see the module's comment).
pub struct Drift {
    w: i32,
    h: i32,
    background: Bitmap,
    lights: Vec<Light>,
    /// Each softness's table of light by the square of the distance (a
    /// fraction of the radius), in 256ths.
    tables: Vec<[u16; TABLE + 1]>,
}

/// The palette the lights take their colours from, and how often each
/// (out of the sum).
const PALETTE: [(u32, u32); 7] =
    [(0x22D3EE, 4), (0x3B82F6, 5), (0x6366F1, 4), (0xA855F7, 4), (0xEC4899, 3), (0xFBBF77, 2), (0xE0F2FE, 2)];

/// Softnesses of the three depths: far, middle, near.
const SOFT: [f32; 3] = [0.18, 0.45, 0.85];

impl Drift {
    pub fn new(w: i32, h: i32, seed: u64) -> Drift {
        let mut rng = Rng::new(seed ^ 0xD21F7);
        let total: u32 = PALETTE.iter().map(|p| p.1).sum();
        let colour = |rng: &mut Rng| {
            let mut pick = rng.below(total);
            for &(c, n) in &PALETTE {
                if pick < n {
                    return hex(c);
                }
                pick -= n;
            }
            hex(PALETTE[0].0)
        };
        let aspect = w as f32 / h.max(1) as f32;
        let mut lights = Vec::new();
        // (how many for a 16:10 screen, radius range, rise range, brightness,
        // depth), far to near, so that near ones are drawn last.
        for (count, (r0, r1), (s0, s1), bright, depth) in [
            (28, (0.009, 0.02), (0.004, 0.008), 0.9, 0),
            (16, (0.03, 0.06), (0.008, 0.014), 0.5, 1),
            (9, (0.09, 0.16), (0.016, 0.026), 0.26, 2),
        ] {
            let n = ((count as f32 * aspect / 1.6) as usize).max(3);
            for _ in 0..n {
                lights.push(Light {
                    u: rng.f32(),
                    v: rng.f32(),
                    r: rng.range(r0, r1),
                    rise: rng.range(s0, s1) as f64,
                    sway: rng.range(0.005, 0.03),
                    sway_rate: rng.range(0.05, 0.16) as f64,
                    sway_from: rng.range(0.0, TAU),
                    colour: colour(&mut rng),
                    bright: bright * rng.range(0.6, 1.2),
                    breathe: rng.range(0.1, 0.35) as f64,
                    breathe_from: rng.range(0.0, TAU),
                    soft: SOFT[depth],
                });
            }
        }
        let tables = SOFT.iter().map(|&soft| table(soft)).collect();
        Drift { w, h, background: background(w, h), lights, tables }
    }
}

/// A disc's light by the square of the distance from its centre (as a
/// fraction of its radius, `TABLE` steps to the edge), in 256ths: flat,
/// its rim a little brighter, its edge `soft`.
fn table(soft: f32) -> [u16; TABLE + 1] {
    let mut t = [0u16; TABLE + 1];
    for (i, v) in t.iter_mut().enumerate() {
        let d = libm::sqrtf(i as f32 / TABLE as f32);
        let rim = 0.82 + 0.18 * smoothstep(0.55, 0.92, d) * (1.0 - soft);
        let edge = 1.0 - smoothstep(1.0 - 0.08 - 0.5 * soft, 1.0, d);
        *v = (rim * edge * 256.0) as u16;
    }
    t
}

/// The background: a deep gradient, a glow of blue low on one side and of
/// violet high on the other, worked out in a [`Field`] and drawn once.
fn background(w: i32, h: i32) -> Bitmap {
    let mut field = Field::new(w, h, crate::field::scale_for(h, 8));
    let (fw, fh) = (w as f32, h as f32);
    let aspect = fw / fh.max(1.0);
    field.paint(
        |y| mix(hex(0x070A1F), hex(0x140A26), smoothstep(0.0, 1.0, y / fh)),
        |&c, x, y| {
            let (u, v) = (x / fw, y / fh);
            let glow = |cu: f32, cv: f32, r: f32| {
                let (du, dv) = ((u - cu) * aspect, v - cv);
                let d2 = (du * du + dv * dv) / (r * r);
                1.0 / (1.0 + d2 * 2.5)
            };
            let blue = glow(0.18, 0.85, 0.7) * 0.22;
            let violet = glow(0.85, 0.2, 0.6) * 0.18;
            let c = mix(c, hex(0x1E3A8A), blue);
            mix(c, hex(0x4C1D95), violet)
        },
    );
    let mut b = Bitmap::new(w, h);
    field.draw(&mut Canvas::for_bitmap(&mut b));
    b
}

impl Saver for Drift {
    fn draw(&mut self, canvas: &mut Canvas, t: f64) {
        let (w, h) = (self.w as usize, self.h as usize);
        let (fw, fh) = (w as f32, h as f32);
        let (pixels, stride) = canvas.pixels_mut();
        let stride = stride as usize;
        for (y, row) in self.background.pixels.chunks_exact(w).enumerate().take(h) {
            pixels[y * stride..y * stride + w].copy_from_slice(row);
        }
        for light in &self.lights {
            let r = light.r * fh;
            let span = fh + 2.0 * r;
            // Rising, and round again from below.
            let y = fh + r
                - drift(
                    t + light.v as f64 * span as f64 / (light.rise * fh as f64),
                    light.rise * fh as f64,
                    span as f64,
                );
            let x = light.u * fw + light.sway * fh * libm::sinf(phase(t, light.sway_rate) + light.sway_from);
            let breathe = 0.75 + 0.25 * libm::sinf(phase(t, light.breathe) + light.breathe_from);
            // It fades in from below and out above, near the edges.
            let edge = smoothstep(-r, fh * 0.15, y) * (1.0 - smoothstep(fh * 0.8, fh + r, y));
            let k = light.bright * breathe * (0.4 + 0.6 * edge);
            if k <= 0.003 {
                continue;
            }
            let depth = SOFT.iter().position(|&s| s == light.soft).unwrap_or(0);
            disc(pixels, stride, w, h, x, y, r, light.colour, k, &self.tables[depth]);
            // Far ones, nearly in focus, spill a little light around them.
            if depth == 0 {
                disc(pixels, stride, w, h, x, y, r * 2.6, light.colour, k * 0.1, &self.tables[2]);
            }
        }
    }
}

/// Adds a disc of light of radius `r` at (`x`, `y`), `k` of `colour` at
/// full brightness, its light by `table`.
#[allow(clippy::too_many_arguments)]
fn disc(
    pixels: &mut [u32],
    stride: usize,
    w: usize,
    h: usize,
    x: f32,
    y: f32,
    r: f32,
    colour: Rgb,
    k: f32,
    table: &[u16; TABLE + 1],
) {
    if r < 0.5 {
        return;
    }
    let x0 = crate::noise::floor(x - r).max(0) as usize;
    let x1 = (libm::ceilf(x + r) as usize).min(w);
    let y0 = crate::noise::floor(y - r).max(0) as usize;
    let y1 = (libm::ceilf(y + r) as usize).min(h);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    // The colour's channels times the brightness, in 256ths of a step per
    // 256th of the table.
    let c: [u32; 3] = core::array::from_fn(|i| (colour[i] * k * 255.0).clamp(0.0, 255.0) as u32);
    let scale = TABLE as f32 / (r * r);
    for py in y0..y1 {
        let dy = py as f32 + 0.5 - y;
        let dy2 = dy * dy;
        if dy2 > r * r {
            continue;
        }
        let row = &mut pixels[py * stride..py * stride + w];
        for (px, out) in row.iter_mut().enumerate().take(x1).skip(x0) {
            let dx = px as f32 + 0.5 - x;
            let i = ((dx * dx + dy2) * scale) as usize;
            if i >= TABLE {
                continue;
            }
            let l = table[i] as u32;
            let t = threshold(px, py);
            let p = *out;
            let ch = |s: u32, c: u32| {
                let v = (((p >> s) & 0xFF) << 8) + c * l + t;
                ((v >> 8).min(255)) << s
            };
            *out = 0xFF00_0000 | ch(16, c[0]) | ch(8, c[1]) | ch(0, c[2]);
            gfx::color::keep_scalar();
        }
    }
}

#[cfg(test)]
mod tests {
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
}
