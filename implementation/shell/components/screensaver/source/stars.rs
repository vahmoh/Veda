// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Stars: many faint ones and a few bright ones, as the wallpapers have
//! them, each twinkling slowly at a pace of its own, drawn as light added
//! to what is under them at the screen's own resolution.
//!
//! A faint star is a point of light shared between the four pixels around
//! it by how near it is to each, so that one that drifts moves smoothly
//! rather than a pixel at a time; a bright one has a small Gaussian disc
//! and a faint halo.

use alloc::vec::Vec;

use gfx::Canvas;
use gfx::color::keep_scalar;

use crate::field::Rgb;
use crate::noise::Rng;

/// A star.
#[derive(Debug, Clone, Copy)]
struct Star {
    /// Where, as fractions of the screen across and down.
    u: f32,
    v: f32,
    /// How bright (0 to 1), and its colour.
    bright: f32,
    tint: Rgb,
    /// How it twinkles: how much, how fast (radians a second), from where.
    twinkle: f32,
    rate: f32,
    phase: f32,
    /// Its depth (0 far, 1 near): how fast it drifts, as the sky does.
    depth: f32,
}

/// A field of stars (see the module's comment).
#[derive(Debug, Clone)]
pub struct Stars {
    stars: Vec<Star>,
}

/// Adds `k` of `color` (0 to 1 each) to pixel `px`, each channel kept at
/// most 255.
#[inline(always)]
pub fn add_light(px: &mut u32, color: Rgb, k: f32) {
    let ch = |shift: u32, c: f32| {
        let v = ((*px >> shift) & 0xFF) as f32 + c * k * 255.0;
        (v.clamp(0.0, 255.0) as u32) << shift
    };
    *px = 0xFF00_0000 | ch(16, color[0]) | ch(8, color[1]) | ch(0, color[2]);
}

impl Stars {
    /// `count` stars for a sky of a screen's shape, where `density(u, v)`
    /// (0 to 1, at fractions of the screen across and down) says how many
    /// of them show there.
    pub fn new(count: usize, seed: u64, density: impl Fn(f32, f32) -> f32) -> Stars {
        let mut rng = Rng::new(seed);
        let mut stars = Vec::with_capacity(count);
        while stars.len() < count {
            let (u, v) = (rng.f32(), rng.f32());
            let r = rng.f32();
            // Most faint, few bright.
            let bright = 0.18 + 0.82 * r * r * r * r * r * r;
            let keep = rng.f32();
            let tint = match rng.f32() {
                t if t < 0.28 => [0.78, 0.86, 1.0],
                t if t < 0.40 => [1.0, 0.90, 0.78],
                _ => [1.0, 1.0, 1.0],
            };
            let star = Star {
                u,
                v,
                bright,
                tint,
                twinkle: rng.range(0.15, 0.6),
                rate: rng.range(0.4, 1.6),
                phase: rng.range(0.0, core::f32::consts::TAU),
                depth: rng.f32(),
            };
            // Fewer where the density is low (and never an endless loop:
            // a star is counted whether kept or not).
            if keep < density(u, v) {
                stars.push(star);
            } else {
                stars.push(Star { bright: 0.0, ..star });
            }
        }
        stars.retain(|s| s.bright > 0.0);
        Stars { stars }
    }

    /// How many stars a sky of `w` x `h` pixels has at `per_megapixel`
    /// (at least a few).
    pub fn count_for(w: i32, h: i32, per_megapixel: f32) -> usize {
        ((w.max(1) as f32 * h.max(1) as f32 / 1e6 * per_megapixel) as usize).max(8)
    }

    /// Draws them at `t` (seconds) over `canvas`, `alpha` of their light (0
    /// to 1), shifted by (`dx`, `dy`) pixels times each one's depth
    /// (drifting, and coming round again at the far edge); `visible(x, y)`
    /// (0 to 1) says how much of a star at a point shows (what is in front
    /// of the sky).
    pub fn draw(&self, canvas: &mut Canvas, t: f32, alpha: f32, drift: (f32, f32), visible: impl Fn(f32, f32) -> f32) {
        let (w, h) = (canvas.width(), canvas.height());
        if w <= 0 || h <= 0 || alpha <= 0.0 {
            return;
        }
        let (fw, fh) = (w as f32, h as f32);
        // Sizes grow with the screen, from a 1080-line one's.
        let unit = (fh / 1080.0).clamp(0.4, 2.5);
        let (pixels, stride) = canvas.pixels_mut();
        let stride = stride as usize;
        for s in &self.stars {
            let k = 0.35 + 0.65 * s.depth;
            let x = wrap(s.u * fw + drift.0 * k, fw);
            let y = wrap(s.v * fh + drift.1 * k, fh);
            let seen = visible(x, y);
            if seen <= 0.0 {
                continue;
            }
            let twinkle = 1.0 - s.twinkle * (0.5 + 0.5 * libm::sinf(s.phase + t * s.rate));
            let b = s.bright * twinkle * alpha * seen;
            if s.bright > 0.55 {
                // A small disc and a halo.
                let sigma = (0.6 + 1.1 * (s.bright - 0.55)) * unit;
                splat(pixels, stride, w, h, x, y, sigma, s.tint, b * 1.4);
                splat(pixels, stride, w, h, x, y, sigma * 3.5, s.tint, b * 0.07);
            } else {
                point(pixels, stride, w, h, x, y, s.tint, b * unit.min(1.0));
            }
        }
    }
}

/// `x` brought into 0 up to `period`.
#[inline]
fn wrap(x: f32, period: f32) -> f32 {
    let r = x % period;
    if r < 0.0 { r + period } else { r }
}

/// A point of `k` light at (`x`, `y`), shared among the four pixels around
/// it.
#[allow(clippy::too_many_arguments)]
fn point(pixels: &mut [u32], stride: usize, w: i32, h: i32, x: f32, y: f32, color: Rgb, k: f32) {
    let (x, y) = (x - 0.5, y - 0.5);
    let (ix, iy) = (crate::noise::floor(x), crate::noise::floor(y));
    let (fx, fy) = (x - ix as f32, y - iy as f32);
    for (dx, dy, wgt) in
        [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)]
    {
        let (px, py) = (ix + dx, iy + dy);
        if px >= 0 && py >= 0 && px < w && py < h {
            add_light(&mut pixels[py as usize * stride + px as usize], color, k * wgt);
        }
    }
}

/// A Gaussian disc of light of `sigma` pixels, `k` bright at its centre,
/// at (`x`, `y`).
#[allow(clippy::too_many_arguments)]
pub fn splat(pixels: &mut [u32], stride: usize, w: i32, h: i32, x: f32, y: f32, sigma: f32, color: Rgb, k: f32) {
    let reach = libm::ceilf(sigma * 2.6) as i32;
    let (cx, cy) = (crate::noise::floor(x), crate::noise::floor(y));
    let inv = -1.0 / (2.0 * sigma * sigma);
    for py in (cy - reach).max(0)..(cy + reach + 1).min(h) {
        let dy = py as f32 + 0.5 - y;
        for px in (cx - reach).max(0)..(cx + reach + 1).min(w) {
            let dx = px as f32 + 0.5 - x;
            let g = crate::field::fast_exp((dx * dx + dy * dy) * inv);
            if g > 0.004 {
                add_light(&mut pixels[py as usize * stride + px as usize], color, k * g);
            }
            keep_scalar();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gfx::Bitmap;

    #[test]
    fn stars_light_the_sky_and_twinkle() {
        let stars = Stars::new(300, 4, |_, v| 1.0 - v);
        let draw = |t: f32| {
            let mut b = Bitmap::filled(320, 200, 0xFF00_0000);
            stars.draw(&mut Canvas::for_bitmap(&mut b), t, 1.0, (0.0, 0.0), |_, _| 1.0);
            b
        };
        let (a, b) = (draw(0.0), draw(1.7));
        let lit = |b: &Bitmap| b.pixels.iter().filter(|&&p| p & 0xFF_FFFF != 0).count();
        assert!(lit(&a) > 300);
        assert!(a.pixels != b.pixels);
        // More at the top, where the density is.
        let top: u32 = a.pixels[..320 * 50].iter().map(|p| p & 0xFF).sum();
        let bottom: u32 = a.pixels[320 * 150..].iter().map(|p| p & 0xFF).sum();
        assert!(top > bottom * 2, "{top} {bottom}");
        // Opaque still.
        assert!(a.pixels.iter().all(|p| p >> 24 == 0xFF));
    }

    #[test]
    fn hidden_stars_are_not_drawn() {
        let stars = Stars::new(200, 1, |_, _| 1.0);
        let mut b = Bitmap::filled(64, 64, 0xFF00_0000);
        stars.draw(&mut Canvas::for_bitmap(&mut b), 0.0, 1.0, (10.0, 5.0), |_, _| 0.0);
        assert!(b.pixels.iter().all(|&p| p == 0xFF00_0000));
    }
}
