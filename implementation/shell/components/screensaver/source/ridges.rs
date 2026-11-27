// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Ridges: the wallpaper's hills at dusk, drifting past as from a train's
//! window. Ridge after ridge fades into the haze towards a low sun; the
//! near ones pass quickly, the far ones hardly at all, and mist pools and
//! moves in the valleys between them.
//!
//! Each ridge is a line of hills (sums of one-dimensional noise, sharpened
//! towards their peaks), scrolled at a pace that falls with its distance.
//! The sky and the sun's glow are soft, in the coarse [`Field`]; the hills
//! are drawn at the screen's resolution, column by column: in each column
//! only the part of each ridge not hidden by the ones in front, so that
//! every pixel is drawn once, its edge shared with what lies behind it by
//! how much of the pixel it covers, and dithered as the field is.

use alloc::vec;
use alloc::vec::Vec;

use gfx::{Canvas, Color};

use crate::field::{Field, Rgb, fast_exp, hex, mix, put_over, smoothstep};
use crate::noise::{Rng, fbm1, noise1};
use crate::stars::Stars;
use crate::{Saver, drift};

/// The field's scale: a sky.
const SCALE: usize = 6;
/// How many ridges, far to near.
const LAYERS: usize = 6;
/// How far the world scrolls before it comes round (pixels of the nearest
/// ridge): a day at its pace.
const WORLD: f64 = 2_000_000.0;

/// The sky, top to the horizon.
const SKY: [(f32, Rgb); 5] =
    [(0.0, hex(0x1E1638)), (0.22, hex(0x3D2752)), (0.36, hex(0x8A4B6E)), (0.46, hex(0xE08A72)), (0.56, hex(0xF6C08A))];
/// The haze the far ridges fade into, and the light of the sun.
const HAZE: Rgb = hex(0xE8A994);
const SUN: Rgb = hex(0xFFE3B0);

/// A ridge.
#[derive(Debug, Clone, Copy)]
struct Ridge {
    /// Its foot's height on the screen, and how high its hills rise (of
    /// the screen's height).
    base: f32,
    rise: f32,
    /// How wide its hills are (of the screen's height), and how fast it
    /// scrolls (screen heights a second).
    scale: f32,
    pace: f64,
    /// Its colour, and how much of the haze is in it.
    colour: Rgb,
    seed: u32,
}

/// The screensaver (see the module's comment).
pub struct Ridges {
    w: i32,
    h: i32,
    field: Field,
    ridges: [Ridge; LAYERS],
    stars: Stars,
    /// Where the sun is (fractions of the screen across and down), and its
    /// radius (of the screen's height).
    sun: (f32, f32, f32),
    /// Each ridge's top at each column, worked out once a frame.
    tops: Vec<[f32; LAYERS]>,
}

impl Ridges {
    pub fn new(w: i32, h: i32, seed: u64) -> Ridges {
        let mut rng = Rng::new(seed ^ 0x81D6E);
        let colours = [hex(0xC48F9C), hex(0xA87185), hex(0x87566F), hex(0x664159), hex(0x4A3046), hex(0x30223A)];
        let ridges = core::array::from_fn(|k| {
            let near = k as f32 / (LAYERS - 1) as f32;
            Ridge {
                base: 0.52 + 0.47 * libm::powf(near, 0.9),
                rise: 0.11 + 0.16 * near,
                scale: 0.32 + 0.5 * near,
                pace: (0.0016 + 0.03 * (near * near) as f64) * rng.range(0.9, 1.1) as f64,
                colour: colours[k],
                seed: rng.next_u32(),
            }
        });
        let count = Stars::count_for(w, h, 260.0);
        Ridges {
            w,
            h,
            field: Field::new(w, h, crate::field::scale_for(h, SCALE)),
            ridges,
            stars: Stars::new(count, seed ^ 0x5A75, |_, v| (1.0 - v * 3.2).clamp(0.0, 1.0)),
            sun: (rng.range(0.56, 0.7), 0.445, 0.032),
            tops: vec![[0.0; LAYERS]; w as usize],
        }
    }
}

/// The sky's colour at `v` down the screen.
fn sky(v: f32) -> Rgb {
    let mut c = SKY[0].1;
    for pair in SKY.windows(2) {
        let ((a, ca), (b, cb)) = (pair[0], pair[1]);
        if v >= a {
            c = mix(ca, cb, smoothstep(a, b, v));
        }
    }
    c
}

impl Ridge {
    /// Its top (pixels from the top of an `h`-pixel screen) at world
    /// position `x` (screen heights).
    fn top(&self, x: f32, h: f32, far: f32) -> f32 {
        let u = x / self.scale;
        // Hills, sharpened towards their peaks (far ones more, as
        // mountains), and a slow swell under them.
        let n = fbm1(u * 1.7, 5, self.seed);
        // Kept within -1 to 1 softly, so that no peak is cut flat.
        let round = 0.5 + 0.5 * n / (1.0 + n.abs() * 0.6);
        // Far away, crags: the creases of another noise turned upwards.
        let peaks = if far > 0.5 {
            let c = fbm1(u * 2.9, 4, self.seed ^ 0xC2A6);
            let crag = 1.0 - (c / (1.0 + c.abs() * 0.6)).abs();
            round + (crag * crag - 0.4) * 0.55 * (far - 0.5) * 2.0
        } else {
            round
        };
        let swell = noise1(u * 0.31, self.seed ^ 0x55);
        (self.base - self.rise * (0.2 + 0.8 * peaks) - 0.05 * swell) * h
    }
}

impl Saver for Ridges {
    fn draw(&mut self, canvas: &mut Canvas, t: f64) {
        let (w, h) = (self.w as f32, self.h as f32);
        let (sx, sy, sr) = self.sun;
        let (sun_x, sun_y, sun_r) = (sx * w, sy * h, sr * h);
        // The sun's light breathes a little, as through moving air.
        let shimmer = 1.0 + 0.04 * libm::sinf(crate::phase(t, 0.37));
        self.field.paint(
            |y| sky(y / h),
            |&c, x, y| {
                let (dx, dy) = ((x - sun_x) / h, (y - sun_y) / h);
                let d2 = dx * dx + dy * dy * 2.2;
                let glow = 0.55 * fast_exp(-d2 * 9.0) * shimmer + 0.22 * fast_exp(-d2 * 60.0);
                mix(c, SUN, glow.min(1.0))
            },
        );
        // Each ridge's top in each column.
        let offsets: [f32; LAYERS] = core::array::from_fn(|k| drift(t, self.ridges[k].pace, WORLD));
        let mut horizon = 0.0f32;
        for (x, tops) in self.tops.iter_mut().enumerate() {
            let fx = (x as f32 + 0.5) / h;
            for (k, r) in self.ridges.iter().enumerate() {
                tops[k] = r.top(fx + offsets[k], h, 1.0 - k as f32 / (LAYERS - 1) as f32);
            }
            horizon = horizon.max(tops.iter().fold(h, |a, &b| a.min(b)));
        }
        // The sky, as far down as it shows anywhere.
        self.field.draw_rows(canvas, 0..(horizon as usize + 2));
        let sky_seen = |_: f32, y: f32| if y < horizon { 1.0 } else { 0.0 };
        self.stars.draw(canvas, t as f32, 0.6, (0.0, 0.0), sky_seen);
        canvas.fill_circle(sun_x, sun_y, sun_r, Color::rgba(255, 244, 222, 245));
        let mist_drift = drift(t, 0.008, 4096.0);
        let (pixels, stride) = canvas.pixels_mut();
        let stride = stride as usize;
        let rows = self.h as usize;
        let fog = 0.07 * h;
        let rim = 0.006 * h;
        for (x, tops) in self.tops.iter().enumerate() {
            // What of each ridge shows in this column: from its top down to
            // the top of the nearest one in front that rises above it.
            let mut spans = [(0.0f32, 0.0f32); LAYERS];
            let mut limit = h;
            for k in (0..LAYERS).rev() {
                let top = tops[k].clamp(-1.0, h);
                spans[k] = if top < limit { (top, limit) } else { (limit, limit) };
                limit = limit.min(top);
            }
            let fx = x as f32 / h;
            for (k, r) in self.ridges.iter().enumerate() {
                let (top, bottom) = spans[k];
                if bottom <= top {
                    continue;
                }
                let far = 1.0 - k as f32 / (LAYERS - 1) as f32;
                // Mist in the valley below it, thicker far away, drifting.
                let front = k == LAYERS - 1;
                let mist = if front {
                    0.0
                } else {
                    (0.25 + 0.55 * far)
                        * (0.55 + 0.45 * noise1(fx * 3.1 + mist_drift * (1.0 + k as f32 * 0.3), r.seed ^ 0x3157))
                };
                let base = mix(r.colour, HAZE, 0.12 * far);
                let edge = mix(r.colour, HAZE, 0.35 + 0.3 * far);
                let first = crate::noise::floor(top).max(0) as usize;
                let last = (libm::ceilf(bottom) as usize).min(rows);
                // From the top of the span down: the rim's light fading,
                // the mist thickening towards the next ridge.
                let mut rim_k = fast_exp(-(first as f32 + 0.5 - top).max(0.0) / rim);
                let rim_step = fast_exp(-1.0 / rim);
                let mut fog_k = fast_exp(-(bottom - (first as f32 + 0.5)).max(0.0) / fog);
                let fog_step = fast_exp(1.0 / fog);
                let shade = if front { 0.3 / (h - top).max(1.0) } else { 0.0 };
                for y in first..last {
                    let mut c = mix(base, edge, rim_k * 0.6);
                    c = mix(c, HAZE, (fog_k * mist).min(0.85));
                    if front {
                        let k = 1.0 - (y as f32 - top).max(0.0) * shade;
                        c = [c[0] * k, c[1] * k, c[2] * k];
                    }
                    let cover = ((y as f32 + 1.0).min(bottom) - (y as f32).max(top)).clamp(0.0, 1.0);
                    put_over(&mut pixels[y * stride + x], c, cover, x, y);
                    rim_k *= rim_step;
                    fog_k = (fog_k * fog_step).min(1.0);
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
}
