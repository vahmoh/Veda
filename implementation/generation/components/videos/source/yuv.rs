// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! RGB to Y'CbCr as the videos store it: BT.709 coefficients, limited
//! ("studio") range, 8 bits, 4:2:0, in fixed point.
//!
//! Luma is `16 + 219 (Kr R + Kg G + Kb B) / 255` with Kr = 0.2126 and
//! Kb = 0.0722; chroma is `128 + 224 (B - Y') / (2 (1 - Kb)) / 255` and
//! `128 + 224 (R - Y') / (2 (1 - Kr)) / 255`, taken from the average of
//! each 2x2 block (the edge pixel stands in for missing ones when a size is
//! odd). The coefficients are scaled by 2^16; the green ones are chosen so
//! that the sums are exact: white gives 235, black 16 and every grey 128
//! for both chroma planes.

/// A picture in 8-bit 4:2:0 Y'CbCr, planes without padding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Yuv420 {
    pub width: usize,
    pub height: usize,
    /// `width` x `height` samples.
    pub y: Vec<u8>,
    /// `ceil(width / 2)` x `ceil(height / 2)` samples each.
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl Yuv420 {
    /// The size of the chroma planes.
    pub fn chroma_size(&self) -> (usize, usize) {
        (self.width.div_ceil(2), self.height.div_ceil(2))
    }
}

/// Fraction bits of the coefficients.
const SHIFT: u32 = 16;

/// Luma: `0.2126 * 219 / 255`, `0.7152 * 219 / 255` and `0.0722 * 219 / 255`
/// (the sum is `219 / 255`, rounded).
const YR: i32 = 11_966;
const YG: i32 = 40_254;
const YB: i32 = 4_064;

/// Cb: `-0.2126 / 1.8556 * 224 / 255`, the rest and `0.5 * 224 / 255`.
const UR: i32 = -6_596;
const UG: i32 = -22_188;
const UB: i32 = 28_784;

/// Cr: `0.5 * 224 / 255`, the rest and `-0.0722 / 1.5748 * 224 / 255`.
const VR: i32 = 28_784;
const VG: i32 = -26_145;
const VB: i32 = -2_639;

/// The channels of a `0xAARRGGBB` pixel (alpha is ignored: pictures are opaque).
#[inline]
fn channels(p: u32) -> (i32, i32, i32) {
    (((p >> 16) & 0xFF) as i32, ((p >> 8) & 0xFF) as i32, (p & 0xFF) as i32)
}

/// Y' of one pixel.
#[inline]
pub fn luma(p: u32) -> u8 {
    let (r, g, b) = channels(p);
    ((YR * r + YG * g + YB * b + (16 << SHIFT) + (1 << (SHIFT - 1))) >> SHIFT) as u8
}

/// Cb and Cr from the sums of four pixels' channels.
#[inline]
fn chroma(r: i32, g: i32, b: i32) -> (u8, u8) {
    // The sums are four times the average: two more bits to shift.
    let s = SHIFT + 2;
    let round = (128 << s) + (1 << (s - 1));
    let u = (UR * r + UG * g + UB * b + round) >> s;
    let v = (VR * r + VG * g + VB * b + round) >> s;
    (u.clamp(0, 255) as u8, v.clamp(0, 255) as u8)
}

/// Converts `width` x `height` opaque `0xAARRGGBB` pixels (row-major).
///
/// # Panics
///
/// If `pixels` is not `width * height` long.
pub fn from_rgb(pixels: &[u32], width: usize, height: usize) -> Yuv420 {
    assert_eq!(pixels.len(), width * height, "the picture's size");
    let y = pixels.iter().map(|&p| luma(p)).collect();
    let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
    let mut u = Vec::with_capacity(cw * ch);
    let mut v = Vec::with_capacity(cw * ch);
    for cy in 0..ch {
        let (y0, y1) = (2 * cy, (2 * cy + 1).min(height - 1));
        for cx in 0..cw {
            let (x0, x1) = (2 * cx, (2 * cx + 1).min(width - 1));
            let (mut r, mut g, mut b) = (0, 0, 0);
            for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
                let (pr, pg, pb) = channels(pixels[y * width + x]);
                r += pr;
                g += pg;
                b += pb;
            }
            let (cb, cr) = chroma(r, g, b);
            u.push(cb);
            v.push(cr);
        }
    }
    Yuv420 { width, height, y, u, v }
}

/// Converts back to `0xFFRRGGBB` pixels (nearest chroma sample), for
/// previews of what the encoder made.
pub fn to_rgb(p: &Yuv420) -> Vec<u32> {
    let (cw, _) = p.chroma_size();
    let mut out = Vec::with_capacity(p.width * p.height);
    for y in 0..p.height {
        for x in 0..p.width {
            let l = (p.y[y * p.width + x] as f32 - 16.0) / 219.0;
            let c = (y / 2) * cw + x / 2;
            let cb = (p.u[c] as f32 - 128.0) / 224.0;
            let cr = (p.v[c] as f32 - 128.0) / 224.0;
            let r = l + 1.5748 * cr;
            let g = l - 0.187_324 * cb - 0.468_124 * cr;
            let b = l + 1.8556 * cb;
            let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
            out.push(0xFF00_0000 | q(r) << 16 | q(g) << 8 | q(b));
        }
    }
    out
}

#[cfg(test)]
#[path = "../../../../../verification/unit/generation/components/videos/yuv/tests.rs"]
mod tests;
