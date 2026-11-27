// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Ribbons: the desktop's wallpaper set moving. Three ribbons of light
//! weave across a deep blue sky, under stars and the faint rays of an
//! aurora.
//!
//! Each ribbon is a band of silk seen from the side: its centre a sum of
//! slow waves, and its width the cosine of a twist that travels along it,
//! so that it turns edge-on (a single bright line) and opens again as it
//! goes. Its two edges catch the light, drawn sharp at the screen's
//! resolution, column by column, as light added (so that where ribbons
//! cross, and where one turns edge-on, they brighten); its face, its glow
//! and the sky are soft, and drawn in the coarse [`Field`].

use alloc::vec;
use alloc::vec::Vec;
use core::f32::consts::TAU;

use gfx::Canvas;

use crate::field::{self, Field, Rgb, add, expose, hex, mix, smoothstep};
use crate::noise::{Rng, fbm1, noise1};
use crate::stars::{Stars, add_light};
use crate::{Saver, drift, phase};

/// The field's scale: its light is soft.
const SCALE: usize = 4;

/// A wave of a ribbon's centre: how far it swings (of the screen's
/// height), how many times across the screen, from where, how fast
/// (radians a second).
#[derive(Debug, Clone, Copy)]
struct Wave {
    amp: f32,
    across: f32,
    from: f32,
    rate: f64,
}

/// A ribbon.
#[derive(Debug, Clone)]
struct Ribbon {
    /// Its height on the screen (a fraction of it), and its waves.
    base: f32,
    waves: [Wave; 3],
    /// Its half-width as it faces the viewer (of the screen's height), how
    /// many half-turns its twist makes across the screen, and how fast the
    /// twist travels (radians a second).
    width: f32,
    twists: f32,
    twist_rate: f64,
    /// Its colours from the left of the screen to the right.
    colours: [Rgb; 4],
    /// How bright it is.
    glow: f32,
}

impl Ribbon {
    /// Its centre's height (pixels) at `u` across (0 to 1), and its
    /// half-width (signed: negative where the twist has turned it over).
    fn at(&self, u: f32, h: f32, phases: &[f32; 4]) -> (f32, f32) {
        let mut y = self.base;
        for (w, p) in self.waves.iter().zip(phases) {
            y += w.amp * libm::sinf(TAU * w.across * u + w.from + p);
        }
        let twist = core::f32::consts::PI * self.twists * u + phases[3];
        (y * h, self.width * h * libm::cosf(twist))
    }

    /// Its colour at `u` across.
    fn colour(&self, u: f32) -> Rgb {
        let x = u.clamp(0.0, 1.0) * 3.0;
        let i = (x as usize).min(2);
        mix(self.colours[i], self.colours[i + 1], x - i as f32)
    }
}

/// The screensaver (see the module's comment).
pub struct Ribbons {
    w: i32,
    h: i32,
    field: Field,
    /// The sky at the field's points: its gradient and blooms, which do not
    /// move.
    sky: Vec<Rgb>,
    ribbons: [Ribbon; 3],
    stars: Stars,
    seed: u32,
    /// Each ribbon's centre and half-width at each of the screen's columns
    /// (worked out once a frame), and at each of the field's.
    columns: Vec<[(f32, f32); 3]>,
    coarse: Vec<[(f32, f32); 3]>,
    /// How bright the aurora's rays are at each of the field's columns.
    rays: Vec<f32>,
}

impl Ribbons {
    pub fn new(w: i32, h: i32, seed: u64) -> Ribbons {
        let mut rng = Rng::new(seed ^ 0x51_1C);
        let mut wave = |amp: f32, across: f32| Wave {
            amp: amp * rng.range(0.8, 1.2),
            across: across * rng.range(0.85, 1.15),
            from: rng.range(0.0, TAU),
            rate: rng.range(0.035, 0.09) as f64 * if rng.f32() < 0.5 { -1.0 } else { 1.0 },
        };
        let ribbons = [
            Ribbon {
                base: 0.47,
                waves: [wave(0.075, 0.55), wave(0.035, 1.3), wave(0.012, 2.9)],
                width: 0.017,
                twists: 2.6,
                twist_rate: 0.22,
                colours: [hex(0x22D3EE), hex(0x38BDF8), hex(0x818CF8), hex(0xA78BFA)],
                glow: 1.0,
            },
            Ribbon {
                base: 0.56,
                waves: [wave(0.06, 0.7), wave(0.03, 1.6), wave(0.01, 3.4)],
                width: 0.013,
                twists: 3.4,
                twist_rate: -0.17,
                colours: [hex(0x5EEAD4), hex(0x60A5FA), hex(0xC4B5FD), hex(0xE879F9)],
                glow: 0.85,
            },
            Ribbon {
                base: 0.68,
                waves: [wave(0.05, 0.6), wave(0.025, 1.45), wave(0.01, 3.1)],
                width: 0.011,
                twists: 2.1,
                twist_rate: 0.13,
                colours: [hex(0x6366F1), hex(0x8B5CF6), hex(0xC026D3), hex(0xF472B6)],
                glow: 0.7,
            },
        ];
        let field = Field::new(w, h, crate::field::scale_for(h, SCALE));
        let fw = field.size().0;
        let sky = Self::sky(w, h, &field);
        let count = Stars::count_for(w, h, 900.0);
        let stars = Stars::new(count, seed ^ 0x57A2, |_, v| (1.05 - v * 1.1).clamp(0.05, 1.0));
        Ribbons {
            w,
            h,
            sky,
            ribbons,
            stars,
            seed: seed as u32,
            columns: vec![[(0.0, 0.0); 3]; w as usize],
            coarse: vec![[(0.0, 0.0); 3]; fw],
            rays: vec![0.0; fw],
            field,
        }
    }

    /// The sky's gradient, blooms and vignette at the field's points.
    fn sky(w: i32, h: i32, field: &Field) -> Vec<Rgb> {
        let (fw, fh) = field.size();
        let s = field.scale() as f32;
        let (fw_px, fh_px) = (w as f32, h as f32);
        // (centre across and down, radius, colour, strength), in fractions
        // of the screen's height, as the procedural wallpaper's.
        let blooms: [(f32, f32, f32, Rgb, f32); 4] = [
            (0.22, 0.30, 0.65, hex(0x3B5BFF), 0.42),
            (0.80, 0.62, 0.60, hex(0xA43BFF), 0.36),
            (0.58, 0.10, 0.42, hex(0x1FD1FF), 0.20),
            (0.45, 0.98, 0.50, hex(0xFF46A0), 0.16),
        ];
        let aspect = fw_px / fh_px;
        let mut out = Vec::with_capacity(fw * fh);
        for j in 0..fh {
            let v = j as f32 * s / fh_px;
            let base = mix(
                mix(hex(0x040720), hex(0x0B0C36), smoothstep(0.0, 0.55, v)),
                hex(0x150829),
                smoothstep(0.5, 1.0, v),
            );
            for i in 0..fw {
                let u = i as f32 * s / fw_px;
                let mut c = base;
                for &(cx, cy, rad, colour, strength) in &blooms {
                    let (dx, dy) = ((u - cx) * aspect, v - cy);
                    let d2 = (dx * dx + dy * dy) / (rad * rad);
                    if d2 < 1.0 {
                        let k = (1.0 - d2) * (1.0 - d2) * strength;
                        c = mix(c, colour, k * 0.38);
                    }
                }
                // Darker towards the corners.
                let (du, dv) = (u - 0.5, v - 0.5);
                let vignette = 1.0 - 0.45 * smoothstep(0.15, 0.75, du * du + dv * dv * 1.4);
                out.push([c[0] * vignette, c[1] * vignette, c[2] * vignette]);
            }
        }
        out
    }

    /// Each ribbon's waves' and twist's phases at `t`.
    fn phases(&self, t: f64) -> [[f32; 4]; 3] {
        let mut out = [[0.0; 4]; 3];
        for (o, r) in out.iter_mut().zip(&self.ribbons) {
            for (p, w) in o.iter_mut().zip(&r.waves) {
                *p = phase(t, w.rate);
            }
            o[3] = phase(t, r.twist_rate);
        }
        out
    }
}

impl Saver for Ribbons {
    fn draw(&mut self, canvas: &mut Canvas, t: f64) {
        let (w, h) = (self.w as f32, self.h as f32);
        let unit = h / 1080.0;
        let phases = self.phases(t);
        let s = self.field.scale() as f32;
        for (i, col) in self.coarse.iter_mut().enumerate() {
            let u = i as f32 * s / w;
            for (k, r) in self.ribbons.iter().enumerate() {
                col[k] = r.at(u, h, &phases[k]);
            }
        }
        // The aurora's rays: bright and dim columns, drifting.
        let (seed, drift_x) = (self.seed, drift(t, 0.012, 4096.0));
        for (i, ray) in self.rays.iter_mut().enumerate() {
            let x = i as f32 * s / h;
            let broad = 0.5 + 0.5 * fbm1(x * 2.2 + drift_x, 3, seed);
            let fine = 0.5 + 0.5 * noise1(x * 23.0 - drift_x * 3.0, seed ^ 7);
            *ray = broad * broad * (0.35 + 0.65 * fine * fine);
        }
        let breathe = 0.85 + 0.15 * libm::sinf(phase(t, 0.21));
        let Ribbons { field, sky, ribbons, coarse, rays, .. } = self;
        let fw = field.size().0;
        let (glow_core, glow_near, glow_far) = (6.0 * unit, 24.0 * unit, 170.0 * unit);
        field.paint(
            |y| {
                let v = y / h;
                // The rays hang from the top third, fading downwards.
                smoothstep(0.0, 0.2, v) * (1.0 - smoothstep(0.25, 0.62, v)) * 0.6
            },
            |&ray_strength, x, y| {
                let (i, j) = ((x / s) as usize, (y / s) as usize);
                let mut c = sky[j * fw + i];
                let mut light = [0.0f32; 3];
                let ray = rays[i] * ray_strength;
                light = add(light, hex(0x2DD4BF), ray * 0.5);
                light = add(light, hex(0x3B82F6), ray * 0.3);
                let u = x / w;
                for (r, &(cy, hw)) in ribbons.iter().zip(&coarse[i]) {
                    let d = ((y - cy).abs() - hw.abs()).max(0.0);
                    let colour = r.colour(u);
                    let (core, near, far) = (d / glow_core, d / glow_near, d / glow_far);
                    let g = r.glow
                        * (0.35 / (1.0 + core * core) + 0.42 / (1.0 + near * near) + 0.07 / (1.0 + far * far))
                        * breathe;
                    light = add(light, colour, g);
                    // The face: lit towards its edges, more as it turns
                    // edge-on.
                    if d == 0.0 && hw.abs() > 0.5 {
                        let across = (y - cy) / hw.abs();
                        let open = (hw.abs() / (r.width * h)).min(1.0);
                        let sheen = (0.10 + 0.22 * across * across) * (1.15 - 0.5 * open);
                        light = add(light, field::mix(colour, [1.0; 3], 0.25), sheen * r.glow);
                    }
                }
                let lit = expose(light, 1.8);
                c = [c[0] + lit[0] * (1.0 - c[0]), c[1] + lit[1] * (1.0 - c[1]), c[2] + lit[2] * (1.0 - c[2])];
                c
            },
        );
        field.draw(canvas);
        self.stars.draw(canvas, t as f32, 0.9, (0.0, 0.0), |_, _| 1.0);
        // The edges, sharp.
        let phases = self.phases(t);
        for (x, col) in self.columns.iter_mut().enumerate() {
            let u = (x as f32 + 0.5) / w;
            for (k, r) in self.ribbons.iter().enumerate() {
                col[k] = r.at(u, h, &phases[k]);
            }
        }
        let (pixels, stride) = canvas.pixels_mut();
        let stride = stride as usize;
        let thickness = (1.7 * unit).max(0.9);
        for (x, col) in self.columns.iter().enumerate() {
            let u = (x as f32 + 0.5) / w;
            let next = self.columns.get(x + 1).unwrap_or(col);
            for (k, r) in self.ribbons.iter().enumerate() {
                let (cy, hw) = col[k];
                let (ny, nhw) = next[k];
                let colour = mix(r.colour(u), [1.0; 3], 0.6);
                let open = (hw.abs() / (r.width * h)).min(1.0);
                // Edge-on, the two edges are one line, brighter.
                let k_light = r.glow * (0.95 + 0.35 * (1.0 - open)) * breathe;
                for (y0, y1) in [(cy - hw, ny - nhw), (cy + hw, ny + nhw)] {
                    let slope = y1 - y0;
                    line_column(
                        pixels,
                        stride,
                        x,
                        self.h,
                        y0,
                        thickness * libm::sqrtf(1.0 + slope * slope),
                        colour,
                        k_light,
                    );
                }
            }
        }
    }
}

/// Light across column `x` of a line whose centre crosses it at `y`,
/// `thickness` pixels tall there: each pixel gets the part of it that it
/// holds, times `k` of `colour`.
#[allow(clippy::too_many_arguments)]
fn line_column(pixels: &mut [u32], stride: usize, x: usize, h: i32, y: f32, thickness: f32, colour: Rgb, k: f32) {
    let (top, bottom) = (y - thickness / 2.0, y + thickness / 2.0);
    let first = crate::noise::floor(top).max(0);
    let last = crate::noise::floor(bottom).min(h - 1);
    for py in first..=last {
        let cover = (bottom.min(py as f32 + 1.0) - top.max(py as f32)).clamp(0.0, 1.0);
        if cover > 0.0 {
            add_light(&mut pixels[py as usize * stride + x], colour, k * cover);
        }
    }
}
