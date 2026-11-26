// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Waves: the pastel wallpaper's layers of colour, cut from paper, rising
//! and falling as slow waves: peach and rose under a pale sky, through
//! lilac and periwinkle to aqua at the bottom. The one light screensaver
//! of the collection, for a room in daylight.
//!
//! Each layer's edge is a sum of slow sine waves, each travelling at a
//! pace of its own, so that the edges never fall into step. Each layer
//! casts a soft shadow on the one behind it, along its edge, which catches
//! a line of light, as paper does. Everything is drawn at the screen's
//! resolution, column by column: in each column only what of each layer
//! the ones in front leave showing, dithered, so that the gentle gradients
//! show no bands.

use alloc::vec;
use alloc::vec::Vec;
use core::f32::consts::TAU;

use gfx::Canvas;

use crate::field::{Rgb, fast_exp, hex};
use crate::noise::Rng;
use crate::{Saver, phase};

/// How many layers in front of the sky.
const LAYERS: usize = 6;

/// The sky, top and bottom.
const SKY: (Rgb, Rgb) = (hex(0xFDEBE3), hex(0xF8D2C6));

/// A layer: its edge's height (of the screen's), its colour at the edge
/// and at its foot, and its waves (how far each swings, how many times
/// across the screen, from where, how fast).
#[derive(Debug, Clone, Copy)]
struct Layer {
    base: f32,
    edge: Rgb,
    foot: Rgb,
    waves: [(f32, f32, f32, f64); 3],
}

impl Layer {
    /// Its edge's height (pixels) at `u` across (0 to 1), its waves at
    /// `phases`.
    fn edge(&self, u: f32, h: f32, phases: &[f32; 3]) -> f32 {
        let mut y = self.base;
        for (&(amp, across, from, _), p) in self.waves.iter().zip(phases) {
            y += amp * libm::sinf(TAU * across * u + from + p);
        }
        y * h
    }
}

/// The screensaver (see the module's comment).
pub struct Waves {
    w: i32,
    h: i32,
    layers: [Layer; LAYERS],
    /// Each layer's edge at each column, worked out once a frame.
    edges: Vec<[f32; LAYERS]>,
}

impl Waves {
    pub fn new(w: i32, h: i32, seed: u64) -> Waves {
        let mut rng = Rng::new(seed ^ 0xA7E5);
        let colours = [
            (hex(0xF9C2AE), hex(0xF5AE9E)),
            (hex(0xF6A9B8), hex(0xEE93AA)),
            (hex(0xDDB0EC), hex(0xC99BE4)),
            (hex(0xB3B8F6), hex(0x9BA5F0)),
            (hex(0x98CDF2), hex(0x84BCEC)),
            (hex(0x8FE0D6), hex(0x7AD3CB)),
        ];
        let layers = core::array::from_fn(|k| {
            let mut wave = |amp: f32, across: f32| {
                let pace = rng.range(0.08, 0.2) as f64 * if rng.f32() < 0.5 { -1.0 } else { 1.0 };
                (amp * rng.range(0.8, 1.2), across * rng.range(0.8, 1.2), rng.range(0.0, TAU), pace)
            };
            Layer {
                base: 0.33 + 0.115 * k as f32,
                edge: colours[k].0,
                foot: colours[k].1,
                waves: [wave(0.032, 0.55), wave(0.016, 1.25), wave(0.006, 2.6)],
            }
        });
        Waves { w, h, layers, edges: vec![[0.0; LAYERS]; w as usize] }
    }
}

impl Saver for Waves {
    fn draw(&mut self, canvas: &mut Canvas, t: f64) {
        let (w, h) = (self.w as f32, self.h as f32);
        let phases: [[f32; 3]; LAYERS] =
            core::array::from_fn(|k| core::array::from_fn(|i| phase(t, self.layers[k].waves[i].3)));
        for (x, edges) in self.edges.iter_mut().enumerate() {
            let u = (x as f32 + 0.5) / w;
            for (k, l) in self.layers.iter().enumerate() {
                edges[k] = l.edge(u, h, &phases[k]);
            }
        }
        let (pixels, stride) = canvas.pixels_mut();
        let stride = stride as usize;
        let rows = self.h as usize;
        // The shadow a layer casts on the one behind, and the light on its
        // edge, in pixels.
        let shadow = (0.022 * h).max(1.0);
        let shine = (0.003 * h).max(0.6);
        for (x, edges) in self.edges.iter().enumerate() {
            // What of each layer shows in this column, from the sky (-1) to
            // the front: from its edge down to the edge of the nearest one
            // in front above which it rises.
            let mut spans = [(0.0f32, 0.0f32); LAYERS + 1];
            let mut limit = h;
            for k in (0..LAYERS).rev() {
                let top = edges[k].clamp(0.0, h);
                spans[k + 1] = if top < limit { (top, limit) } else { (limit, limit) };
                limit = limit.min(top);
            }
            spans[0] = (0.0, limit);
            for (k, &(top, bottom)) in spans.iter().enumerate() {
                if bottom <= top {
                    continue;
                }
                let (edge, foot, span_top) = if k == 0 {
                    (SKY.0, SKY.1, 0.0)
                } else {
                    let l = &self.layers[k - 1];
                    (l.edge, l.foot, l.base * h - 0.06 * h)
                };
                // The gradient runs over the layer's own depth, the same in
                // every column.
                let depth = if k == 0 { h * 0.45 } else { h * 0.16 };
                let first = crate::noise::floor(top).max(0) as usize;
                let last = (libm::ceilf(bottom) as usize).min(rows);
                let front = k == LAYERS;
                // The shadow of what is in front, thickening towards its
                // edge at the bottom of the span; the light along this
                // layer's own edge at its top.
                // In integers, a row at a time: the gradient over the
                // layer's depth, the shadow (growing by a factor each row
                // down) and the light (shrinking).
                // The gradient's line (unclamped, so that every column
                // follows the same one, clamped between its ends).
                let inv_depth = 1.0 / depth;
                let fixed = |v: f32| (v * 65280.0) as i32;
                let from = (first as f32 - span_top) * inv_depth;
                let mut acc: [i32; 3] = core::array::from_fn(|c| fixed(edge[c] + (foot[c] - edge[c]) * from));
                let step: [i32; 3] = core::array::from_fn(|c| fixed((foot[c] - edge[c]) * inv_depth));
                let lo: [i32; 3] = core::array::from_fn(|c| fixed(edge[c]).min(fixed(foot[c])));
                let hi: [i32; 3] = core::array::from_fn(|c| fixed(edge[c]).max(fixed(foot[c])));
                // 4096ths: how dark (at most 16%) and how lit (at most 45%).
                // (Started only where it is large enough to grow in
                // integers: further up it is nothing.)
                let dark_row = if front { last } else { (bottom - shadow * 9.0).max(first as f32) as usize };
                let mut dark = 0.0f32;
                let dark_step = fast_exp(1.0 / shadow);
                let mut light =
                    if k == 0 { 0.0 } else { fast_exp(-(first as f32 + 0.5 - top).max(0.0) / shine) * 0.45 * 65536.0 };
                let light_step = fast_exp(-1.0 / shine);
                for y in first..last {
                    if y == dark_row {
                        dark = fast_exp(-(bottom - (y as f32 + 0.5)).max(0.0) / shadow) * 0.16 * 65536.0;
                    }
                    let t = crate::field::threshold(x, y) as i32;
                    let keep = 65536 - dark.min(10486.0) as i32;
                    let lit = light.min(29491.0) as i32;
                    let ch = |c: usize| {
                        let g = acc[c].clamp(lo[c], hi[c]);
                        let shaded = ((g as i64 * keep as i64) >> 16) as i32;
                        let v = shaded + (((65280 - shaded) as i64 * lit as i64) >> 16) as i32;
                        (((v + t) >> 8) as u32).min(255)
                    };
                    let (r, g, b) = (ch(0), ch(1), ch(2));
                    let px = &mut pixels[y * stride + x];
                    let colour = 0xFF00_0000 | r << 16 | g << 8 | b;
                    if y == first || y + 1 == last {
                        let cover = ((y as f32 + 1.0).min(bottom) - (y as f32).max(top)).clamp(0.0, 1.0);
                        let a = (cover * 256.0) as u32;
                        let under = *px;
                        let blend =
                            |s: u32| ((((under >> s) & 0xFF) * (256 - a) + ((colour >> s) & 0xFF) * a) >> 8) << s;
                        *px = 0xFF00_0000 | blend(16) | blend(8) | blend(0);
                    } else {
                        *px = colour;
                    }
                    acc = [acc[0] + step[0], acc[1] + step[1], acc[2] + step[2]];
                    dark = (dark * dark_step).min(65536.0);
                    light *= light_step;
                    gfx::color::keep_scalar();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
}
