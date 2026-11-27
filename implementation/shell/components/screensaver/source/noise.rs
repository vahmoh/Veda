// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Randomness that repeats: a hash, a small generator, and gradient noise
//! (Perlin's) in one and two dimensions, with its sums over octaves.
//!
//! Every screensaver draws from a seed, so that it draws the same picture
//! for the same moment (its tests compare frames), and the noise is smooth
//! in space and time, so that what it shapes (a ribbon, a cloud, a ridge)
//! drifts rather than flickers. Only `f32` arithmetic and integer hashing:
//! the noise is evaluated per pixel of a coarse picture, which `libm`'s
//! calls would slow.

use core::f32::consts::TAU;

/// A well-mixed 32-bit hash of `x` (lowbias32, Chris Wellons's).
#[inline(always)]
pub fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

/// The hash of lattice point (`x`, `y`) for `seed`.
#[inline(always)]
fn hash2(x: i32, y: i32, seed: u32) -> u32 {
    hash((x as u32).wrapping_mul(0x8DA6_B343) ^ (y as u32).wrapping_mul(0xD816_3841) ^ seed)
}

/// The largest integer at most `x` (for `x` within `i32`'s range), without
/// a call into `libm`.
#[inline(always)]
pub fn floor(x: f32) -> i32 {
    let i = x as i32;
    if x < i as f32 { i - 1 } else { i }
}

/// Perlin's fade: 0 at 0, 1 at 1, flat at both (no seams between cells).
#[inline(always)]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline(always)]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Sixteen directions around the circle, for the lattice's gradients.
const GRADIENTS: [(f32, f32); 16] = {
    let mut g = [(0.0, 0.0); 16];
    let mut i = 0;
    while i < 16 {
        // cos and sin of i/16 of a turn, by their Taylor series (const fn).
        let a = i as f32 * TAU / 16.0;
        let (mut s, mut c, mut term_s, mut term_c) = (0.0, 0.0, a, 1.0);
        let mut k = 0;
        while k < 12 {
            s += term_s;
            c += term_c;
            term_s *= -a * a / (((2 * k + 2) * (2 * k + 3)) as f32);
            term_c *= -a * a / (((2 * k + 1) * (2 * k + 2)) as f32);
            k += 1;
        }
        g[i] = (c, s);
        i += 1;
    }
    g
};

/// Two-dimensional gradient noise at (`x`, `y`): smooth, about -0.7 to
/// 0.7, 0 at every lattice point, varying over about one unit.
#[inline]
pub fn noise2(x: f32, y: f32, seed: u32) -> f32 {
    let (xi, yi) = (floor(x), floor(y));
    let (tx, ty) = (x - xi as f32, y - yi as f32);
    let dot = |ix: i32, iy: i32, dx: f32, dy: f32| {
        let (gx, gy) = GRADIENTS[(hash2(ix, iy, seed) & 15) as usize];
        gx * dx + gy * dy
    };
    let n00 = dot(xi, yi, tx, ty);
    let n10 = dot(xi + 1, yi, tx - 1.0, ty);
    let n01 = dot(xi, yi + 1, tx, ty - 1.0);
    let n11 = dot(xi + 1, yi + 1, tx - 1.0, ty - 1.0);
    let (u, v) = (fade(tx), fade(ty));
    lerp(lerp(n00, n10, u), lerp(n01, n11, u), v)
}

/// One-dimensional gradient noise at `x`: smooth, about -0.5 to 0.5.
#[inline]
pub fn noise1(x: f32, seed: u32) -> f32 {
    let xi = floor(x);
    let t = x - xi as f32;
    let slope = |i: i32| (hash(i as u32 ^ seed.wrapping_mul(0x9E37_79B9)) >> 8) as f32 * (2.0 / 16_777_216.0) - 1.0;
    lerp(slope(xi) * t, slope(xi + 1) * (t - 1.0), fade(t))
}

/// `octaves` of [`noise2`], each twice as fine and half as strong as the
/// last, and turned against it (so that the lattice's grain does not line
/// up): about -1 to 1.
#[inline]
pub fn fbm2(x: f32, y: f32, octaves: u32, seed: u32) -> f32 {
    // About 37 degrees, with a growth of two.
    const C: f32 = 1.6;
    const S: f32 = 1.2;
    let (mut x, mut y) = (x, y);
    let (mut sum, mut amp, mut norm) = (0.0, 1.0, 0.0);
    for i in 0..octaves {
        sum += amp * noise2(x, y, seed.wrapping_add(i.wrapping_mul(0x632B_E5AB)));
        norm += amp;
        amp *= 0.5;
        (x, y) = (C * x - S * y, S * x + C * y);
    }
    sum / norm * 1.4
}

/// `octaves` of creases of [`noise2`]: 1 along the lines where the noise
/// crosses 0, falling away from them, each octave twice as fine and half
/// as strong as the last; about 0 to 1. Filaments, crags.
#[inline]
pub fn ridged2(x: f32, y: f32, octaves: u32, seed: u32) -> f32 {
    const C: f32 = 1.6;
    const S: f32 = 1.2;
    let (mut x, mut y) = (x, y);
    let (mut sum, mut amp, mut norm) = (0.0, 1.0, 0.0);
    for i in 0..octaves {
        let n = 1.0 - (noise2(x, y, seed.wrapping_add(i.wrapping_mul(0x632B_E5AB))) * 1.6).abs().min(1.0);
        sum += amp * n * n;
        norm += amp;
        amp *= 0.5;
        (x, y) = (C * x - S * y, S * x + C * y);
    }
    sum / norm
}

/// `octaves` of [`noise1`], each twice as fine and half as strong as the
/// last: about -1 to 1.
#[inline]
pub fn fbm1(x: f32, octaves: u32, seed: u32) -> f32 {
    let (mut x, mut sum, mut amp, mut norm) = (x, 0.0, 1.0, 0.0);
    for i in 0..octaves {
        sum += amp * noise1(x, seed.wrapping_add(i.wrapping_mul(0x632B_E5AB)));
        norm += amp;
        amp *= 0.5;
        x = x * 2.03 + 17.1;
    }
    sum / norm * 2.0
}

/// A small, fast generator of numbers that repeat for a seed
/// (xorshift64*).
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        // Never zero, whatever the seed.
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }

    /// A number from 0 up to 1.
    pub fn f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    /// A number from `a` up to `b`.
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f32()
    }

    /// A number below `n` (`n` at least 1).
    pub fn below(&mut self, n: u32) -> u32 {
        ((self.next_u32() as u64 * n.max(1) as u64) >> 32) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gradients_go_round_the_circle() {
        for (i, &(c, s)) in GRADIENTS.iter().enumerate() {
            let a = i as f32 * TAU / 16.0;
            assert!((c - libm::cosf(a)).abs() < 1e-5 && (s - libm::sinf(a)).abs() < 1e-5, "{i}");
        }
    }

    #[test]
    fn noise_is_smooth_bounded_and_repeats() {
        let mut prev = noise2(0.0, 0.3, 7);
        for i in 1..4000 {
            let x = i as f32 * 0.01;
            let n = noise2(x, 0.3, 7);
            assert!(n.abs() < 1.0, "{x}: {n}");
            // A hundredth of a unit moves it little.
            assert!((n - prev).abs() < 0.05, "{x}");
            prev = n;
            assert_eq!(n, noise2(x, 0.3, 7));
            assert!(noise1(x, 3).abs() < 1.0);
            assert!(fbm2(x, -x, 5, 9).abs() <= 1.5);
            assert!(fbm1(x, 5, 9).abs() <= 1.5);
        }
        // Zero on the lattice, and not elsewhere.
        assert_eq!(noise2(3.0, -2.0, 1), 0.0);
        assert!((0..100).map(|i| noise2(i as f32 * 0.37 + 0.1, 0.5, 1).abs()).sum::<f32>() > 1.0);
        // Another seed, another field.
        assert_ne!(noise2(0.5, 0.5, 1), noise2(0.5, 0.5, 2));
    }

    #[test]
    fn floor_is_the_floor() {
        for x in [-2.5f32, -2.0, -0.1, 0.0, 0.1, 1.0, 1.9, 1e6] {
            assert_eq!(floor(x), libm::floorf(x) as i32, "{x}");
        }
    }

    #[test]
    fn the_generator_spreads_evenly() {
        let mut r = Rng::new(0);
        let mut counts = [0u32; 10];
        for _ in 0..10_000 {
            let v = r.f32();
            assert!((0.0..1.0).contains(&v));
            counts[(v * 10.0) as usize] += 1;
        }
        assert!(counts.iter().all(|&c| (800..1200).contains(&c)), "{counts:?}");
        assert!((0..1000).all(|_| r.below(7) < 7));
    }
}
