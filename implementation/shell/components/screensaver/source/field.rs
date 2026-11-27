// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A picture made coarse and drawn fine: what the screensavers' soft
//! light (glows, clouds, curtains, skies) is drawn as.
//!
//! Light that is soft changes little from one pixel to the next, so a
//! screensaver works out its colour at one point in [`Field::scale`] across
//! and down (a sixteenth of the pixels, for a scale of 4), and
//! [`Field::draw`] spreads it over the whole screen: enlarged by linear
//! interpolation, with eight bits of fraction carried to the last step,
//! and dithered there by an 8x8 ordered (Bayer) pattern, as the splash is.
//! Dark gradients, which are most of a screensaver, would otherwise show
//! as bands a tenth of the screen tall. What has edges (stars, rings,
//! ridges) is drawn over it at the screen's own resolution.
//!
//! [`Field::draw`] is the one loop over every pixel of every frame, so it
//! is kept lean: per pixel, three additions of a step worked out once per
//! cell, the pattern's threshold, and the packing (no division, no
//! floating point, no bounds checks in the inner loop), and scalar
//! (`gfx::color::keep_scalar`), as TCG emulates SSE's shuffles slowly.

use alloc::vec;
use alloc::vec::Vec;

use gfx::Canvas;
use gfx::color::keep_scalar;

/// A colour: red, green and blue, 0 to 1 (more is clipped as it is drawn).
pub type Rgb = [f32; 3];

/// The 8x8 Bayer pattern's thresholds, in 65536ths of a step: `(2b + 1)`
/// 512ths for the pattern's `b` (0 to 63), so that they average a half.
const BAYER: [[i32; 8]; 8] = {
    let mut m = [[0; 8]; 8];
    let mut y = 0;
    while y < 8 {
        let mut x = 0;
        while x < 8 {
            // Each power of two of the square spreads its thresholds evenly
            // (as `splash::bayer`).
            let l0 = (2 * (x & 1) + 3 * (y & 1)) & 3;
            let l1 = (2 * ((x >> 1) & 1) + 3 * ((y >> 1) & 1)) & 3;
            let l2 = (2 * ((x >> 2) & 1) + 3 * ((y >> 2) & 1)) & 3;
            let b = 16 * l0 + 4 * l1 + l2;
            m[y][x] = (2 * b as i32 + 1) * 512;
            x += 1;
        }
        y += 1;
    }
    m
};

/// The ordered dither's threshold at pixel (`x`, `y`), in 256ths of a step
/// (for drawing that dithers as [`Field::draw`] does).
#[inline(always)]
pub fn threshold(x: usize, y: usize) -> u32 {
    (BAYER[y & 7][x & 7] >> 8) as u32
}

/// The scale for a field on an `h`-pixel screen whose light is as soft as
/// one of scale `at_1080` on a 1080-line screen: the screensavers' shapes
/// grow with the screen, so the field does too, keeping as many of its
/// pixels across each (a small preview's field is as fine for its size as
/// a large screen's, and a 4K screen's costs no more than a 1080-line
/// one's).
pub fn scale_for(h: i32, at_1080: usize) -> usize {
    ((at_1080 as f32 * h as f32 / 1080.0 + 0.5) as usize).clamp(1, at_1080 * 2)
}

/// A coarse picture (see the module's comment).
pub struct Field {
    /// How many of the screen's pixels across one of its own is.
    scale: usize,
    /// Its size: enough to cover a screen of the size it was made for, one
    /// more across and down (the last pixels of the screen blend towards
    /// it).
    width: usize,
    height: usize,
    pixels: Vec<Rgb>,
    /// One row of the screen's colours as it is drawn, in 65536ths of a
    /// step: kept, so that drawing allocates nothing.
    row: Vec<[i32; 3]>,
}

impl Field {
    /// A field for a `w` x `h` screen, one of its pixels for every `scale`
    /// of the screen's across and down.
    pub fn new(w: i32, h: i32, scale: usize) -> Field {
        let scale = scale.max(1);
        let width = w.max(1) as usize / scale + 2;
        let height = h.max(1) as usize / scale + 2;
        Field { scale, width, height, pixels: vec![[0.0; 3]; width * height], row: vec![[0; 3]; width] }
    }

    pub fn scale(&self) -> usize {
        self.scale
    }

    /// Its size, in its own pixels.
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Works out every pixel: `f(x, y)` is the colour at the screen's
    /// point (`x`, `y`), which pixel (`i`, `j`) stands for at (`i * scale`,
    /// `j * scale`). Row by row, top to bottom; `row(y)` is called before
    /// each, for what is the same across it.
    pub fn paint<R>(&mut self, mut row: impl FnMut(f32) -> R, mut f: impl FnMut(&R, f32, f32) -> Rgb) {
        let s = self.scale as f32;
        for (j, line) in self.pixels.chunks_exact_mut(self.width).enumerate() {
            let y = j as f32 * s;
            let r = row(y);
            for (i, px) in line.iter_mut().enumerate() {
                *px = f(&r, i as f32 * s, y);
            }
        }
    }

    /// Works out every pixel, as [`Field::paint`] does, for a picture
    /// that changes slowly: `f(x, y, s)` is the colour at the screen's
    /// point (`x`, `y`) at the moment `s`. It is worked out only at moments
    /// `slow`'s interval apart, a few rows at each frame (as many as keep
    /// pace with the time), and shown between them blended: what would
    /// cost each frame the whole field costs it a part, and a frame drawn
    /// long after the last works it all out anew.
    pub fn paint_slowly(&mut self, slow: &mut Slow, t: f64, f: impl Fn(f32, f32, f64) -> Rgb) {
        let (w, h, s) = (self.width, self.height, self.scale as f32);
        let n = w * h;
        let row = |key: &mut Vec<Rgb>, j: usize, at: f64| {
            let y = j as f32 * s;
            for (i, px) in key[j * w..(j + 1) * w].iter_mut().enumerate() {
                *px = f(i as f32 * s, y, at);
            }
        };
        let interval = slow.interval;
        let fresh = match slow.at {
            None => true,
            Some(at) => t < at || t >= at + 2.0 * interval || slow.keys[0].len() != n,
        };
        if fresh {
            for k in &mut slow.keys {
                k.resize(n, [0.0; 3]);
            }
            for j in 0..h {
                row(&mut slow.keys[0], j, t);
                row(&mut slow.keys[1], j, t + interval);
            }
            slow.at = Some(t);
            slow.rows = 0;
        }
        let mut at = slow.at.unwrap_or(t);
        if t >= at + interval {
            // The one being worked out is wanted now: finished, it moves up.
            for j in slow.rows..h {
                row(&mut slow.keys[2], j, at + 2.0 * interval);
            }
            slow.keys.rotate_left(1);
            at += interval;
            slow.at = Some(at);
            slow.rows = 0;
        }
        let p = ((t - at) / interval).clamp(0.0, 1.0);
        // Rows enough to finish in time, and a little ahead.
        let due = (((p + 0.15) * h as f64) as usize + 1).min(h);
        for j in slow.rows..due {
            row(&mut slow.keys[2], j, at + 2.0 * interval);
        }
        slow.rows = slow.rows.max(due);
        let k = p as f32;
        for ((px, a), b) in self.pixels.iter_mut().zip(&slow.keys[0]).zip(&slow.keys[1]) {
            *px = mix(*a, *b, k);
        }
    }

    /// Pixel (`i`, `j`), to change by hand (`None` outside the field).
    pub fn get_mut(&mut self, i: usize, j: usize) -> Option<&mut Rgb> {
        if i < self.width && j < self.height { self.pixels.get_mut(j * self.width + i) } else { None }
    }

    /// Draws it over every pixel of `canvas` (whose size it was made for,
    /// or smaller), opaque.
    pub fn draw(&mut self, canvas: &mut Canvas) {
        self.draw_rows(canvas, 0..usize::MAX);
    }

    /// Draws it over `rows` of `canvas` alone (where nothing else will be
    /// drawn over it).
    pub fn draw_rows(&mut self, canvas: &mut Canvas, rows: core::ops::Range<usize>) {
        let (w, h) = (canvas.width().max(0) as usize, canvas.height().max(0) as usize);
        let (pixels, stride) = canvas.pixels_mut();
        let stride = stride as usize;
        let (s, fw) = (self.scale, self.width);
        // Columns of the field that the screen's width reaches (the last
        // one's right neighbour included).
        let cols = (w.saturating_sub(1) / s + 2).min(fw);
        let unit = 255.0 * 65536.0;
        for y in rows.start..rows.end.min(h).min(pixels.len() / stride.max(1)) {
            let (j, wy) = (y / s, (y % s) as f32 / s as f32);
            if j + 1 >= self.height {
                break;
            }
            let above = &self.pixels[j * fw..j * fw + cols];
            let below = &self.pixels[(j + 1) * fw..(j + 1) * fw + cols];
            // The row, between the field's rows above and below it.
            for ((out, a), b) in self.row.iter_mut().zip(above).zip(below) {
                for c in 0..3 {
                    let v = a[c] + (b[c] - a[c]) * wy;
                    out[c] = (v.clamp(0.0, 1.0) * unit) as i32;
                }
            }
            let bayer = &BAYER[y & 7];
            let line = &mut pixels[y * stride..y * stride + w];
            // Across: from each of the field's pixels to the next, a step
            // at a time.
            let mut x = 0;
            for pair in self.row[..cols].windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let n = s.min(w - x) as i32;
                let step = [(b[0] - a[0]) / s as i32, (b[1] - a[1]) / s as i32, (b[2] - a[2]) / s as i32];
                let mut acc = a;
                for px in &mut line[x..x + n as usize] {
                    let t = bayer[x & 7];
                    let r = ((acc[0] + t) >> 16).min(255) as u32;
                    let g = ((acc[1] + t) >> 16).min(255) as u32;
                    let b = ((acc[2] + t) >> 16).min(255) as u32;
                    *px = 0xFF00_0000 | r << 16 | g << 8 | b;
                    acc = [acc[0] + step[0], acc[1] + step[1], acc[2] + step[2]];
                    x += 1;
                    keep_scalar();
                }
                if x >= w {
                    break;
                }
            }
        }
    }
}

/// A field whose picture changes slowly (see [`Field::paint_slowly`]): its
/// pictures at moments `interval` seconds apart, the one before now, the
/// one after, and the one after that, being worked out a few rows at a
/// time.
pub struct Slow {
    interval: f64,
    keys: [Vec<Rgb>; 3],
    /// The moment of `keys[0]` (`None` until the first frame).
    at: Option<f64>,
    /// How many rows of `keys[2]` are worked out.
    rows: usize,
}

impl Slow {
    pub fn new(interval: f64) -> Slow {
        Slow { interval: interval.max(0.01), keys: [Vec::new(), Vec::new(), Vec::new()], at: None, rows: 0 }
    }
}

/// Writes `c` to pixel `px` at (`x`, `y`), opaque, dithered as
/// [`Field::draw`] dithers (for what is drawn at the screen's resolution in
/// smooth gradients: hills, waves).
#[inline(always)]
pub fn put(px: &mut u32, c: Rgb, x: usize, y: usize) {
    let t = threshold(x, y);
    let ch = |v: f32| (((v.clamp(0.0, 1.0) * 65280.0) as u32 + t) >> 8).min(255);
    *px = 0xFF00_0000 | ch(c[0]) << 16 | ch(c[1]) << 8 | ch(c[2]);
}

/// Like [`put`], but over what is there by `cover` (0 to 1): the pixel an
/// edge crosses.
#[inline(always)]
pub fn put_over(px: &mut u32, c: Rgb, cover: f32, x: usize, y: usize) {
    if cover >= 0.999 {
        return put(px, c, x, y);
    }
    let under = *px;
    let a = (cover.clamp(0.0, 1.0) * 256.0) as u32;
    put(px, c, x, y);
    let blend = |s: u32| ((((under >> s) & 0xFF) * (256 - a) + ((*px >> s) & 0xFF) * a) >> 8) << s;
    *px = 0xFF00_0000 | blend(16) | blend(8) | blend(0);
}

/// Fills rows `rows` of column `x` with a gradient, dithered: `from` at
/// the first row, `step` added at each row after it, each channel kept
/// between `from`'s and `to`'s (where the gradient ends). Integers only,
/// for the bulk of a hill or a wave, which is most of the screen.
#[allow(clippy::too_many_arguments)]
pub fn fill_column(
    pixels: &mut [u32],
    stride: usize,
    x: usize,
    rows: core::ops::Range<usize>,
    from: Rgb,
    to: Rgb,
    step: Rgb,
) {
    let fixed = |v: f32| (v.clamp(0.0, 1.0) * 65280.0) as i32;
    let mut acc = [fixed(from[0]), fixed(from[1]), fixed(from[2])];
    let d = [(step[0] * 65280.0) as i32, (step[1] * 65280.0) as i32, (step[2] * 65280.0) as i32];
    let lo: [i32; 3] = core::array::from_fn(|c| fixed(from[c]).min(fixed(to[c])));
    let hi: [i32; 3] = core::array::from_fn(|c| fixed(from[c]).max(fixed(to[c])));
    for y in rows {
        let t = threshold(x, y) as i32;
        let ch = |c: usize| (((acc[c].clamp(lo[c], hi[c]) + t) >> 8) as u32).min(255);
        pixels[y * stride + x] = 0xFF00_0000 | ch(0) << 16 | ch(1) << 8 | ch(2);
        acc = [acc[0] + d[0], acc[1] + d[1], acc[2] + d[2]];
        keep_scalar();
    }
}

/// `c` with each channel taken from 0 to `k` (light added and kept in
/// range, rather than clipped hard): `1 - e^(-k c)`, for light that adds
/// up (glows over glows) to stay saturated in colour as it brightens.
#[inline]
pub fn expose(c: Rgb, k: f32) -> Rgb {
    let f = |v: f32| 1.0 - fast_exp(-k * v.max(0.0));
    [f(c[0]), f(c[1]), f(c[2])]
}

/// e^x for `x` at most 0, to a few parts in a thousand (enough for a
/// colour): by 2^(x / ln 2), its whole part in the exponent's bits and its
/// fraction by a polynomial.
#[inline(always)]
pub fn fast_exp(x: f32) -> f32 {
    let x = x.max(-80.0) * core::f32::consts::LOG2_E;
    let whole = crate::noise::floor(x);
    let f = x - whole as f32;
    // 2^f on [0, 1).
    let p = 1.0 + f * (0.695_976 + f * (0.226_131 + f * 0.078_022));
    f32::from_bits(((whole + 127).max(0) as u32) << 23) * p
}

/// `a` mixed with `b`, `t` of the way (0 to 1).
#[inline(always)]
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// `a` with `b` times `k` added.
#[inline(always)]
pub fn add(a: Rgb, b: Rgb, k: f32) -> Rgb {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}

/// `0xRRGGBB` as a colour.
pub const fn hex(rgb: u32) -> Rgb {
    [((rgb >> 16) & 0xFF) as f32 / 255.0, ((rgb >> 8) & 0xFF) as f32 / 255.0, (rgb & 0xFF) as f32 / 255.0]
}

/// 0 below `a`, 1 above `b`, and smoothly between.
#[inline(always)]
pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gfx::Bitmap;

    fn drawn(field: &mut Field, w: i32, h: i32) -> Bitmap {
        let mut b = Bitmap::new(w, h);
        field.draw(&mut Canvas::for_bitmap(&mut b));
        b
    }

    #[test]
    fn the_pattern_spreads_its_thresholds() {
        let mut all: Vec<i32> = BAYER.iter().flatten().copied().collect();
        all.sort();
        let expected: Vec<i32> = (0..64).map(|b| (2 * b + 1) * 512).collect();
        assert_eq!(all, expected);
    }

    #[test]
    fn it_covers_the_screen_opaque() {
        for (w, h, s) in [(1280, 800, 4), (1366, 768, 4), (1920, 1200, 6), (7, 5, 4), (1, 1, 8), (333, 17, 1)] {
            let mut f = Field::new(w, h, s);
            f.paint(|_| (), |_, x, y| [x / w as f32, y / h as f32, 0.5]);
            let b = drawn(&mut f, w, h);
            assert!(b.pixels.iter().all(|p| p >> 24 == 0xFF), "{w}x{h}");
        }
    }

    #[test]
    fn a_flat_colour_stays_flat_and_a_ramp_rises() {
        let mut f = Field::new(64, 16, 4);
        f.paint(|_| (), |_, _, _| [0.5, 0.25, 1.0]);
        let b = drawn(&mut f, 64, 16);
        // 127.5 dithers between 127 and 128, half and half.
        let reds: Vec<u32> = b.pixels.iter().map(|p| (p >> 16) & 0xFF).collect();
        assert!(reds.iter().all(|&r| r == 127 || r == 128));
        let high = reds.iter().filter(|&&r| r == 128).count();
        assert_eq!(high * 2, reds.len());
        assert!(b.pixels.iter().all(|p| p & 0xFF == 255));
        // A ramp across: each column's average is no less than the last's.
        let mut f = Field::new(256, 8, 4);
        f.paint(|_| (), |_, x, _| [x / 256.0, 0.0, 0.0]);
        let b = drawn(&mut f, 256, 8);
        let mean = |x: i32| (0..8).map(|y| (b.get(x, y) >> 16) & 0xFF).sum::<u32>();
        assert!((1..256).all(|x| mean(x) + 8 >= mean(x - 1)));
        assert!(mean(0) < 8 && mean(255) > 240 * 8);
    }

    #[test]
    fn exposure_keeps_light_in_range() {
        assert_eq!(expose([0.0; 3], 1.0), [0.0; 3]);
        let bright = expose([10.0, 1.0, 0.1], 1.0);
        assert!(bright.iter().all(|&v| (0.0..=1.0).contains(&v)));
        assert!(bright[0] > bright[1] && bright[1] > bright[2]);
        for x in [-0.01f32, -0.5, -1.0, -3.3, -10.0] {
            assert!((fast_exp(x) - libm::expf(x)).abs() < 2e-3 * libm::expf(x).max(1e-3), "{x}");
        }
    }
}
