// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Soft drop shadows, rendered as cached nine-slice images.
//!
//! A shadow is the blurred silhouette of a rounded rectangle. Its corners
//! are rendered once per (radius, blur) pair into a small alpha mask; along
//! the edges the shadow is constant, so drawing a shadow of any size costs
//! four corner blits plus a few row/column fills — cheap enough to redo
//! every frame. [`Canvas::draw_shadow`] keeps the templates it makes in the
//! canvas's [`DrawCache`](crate::DrawCache).

use alloc::vec::Vec;

// Float math under `no_std` (std, linked into host tests, has these inherently).
#[allow(unused_imports)]
use num_traits::Float;

use crate::bitmap::Bitmap;
use crate::canvas::{Canvas, blend_cov};
use crate::color::{Color, blend_run, keep_scalar, scale};
use crate::geom::Rect;

/// Smooth falloff approximating a Gaussian-blurred edge: 1 well inside,
/// 0.5 at the edge, 0 at `blur` pixels outside.
fn falloff(signed_distance: f32, blur: f32) -> f32 {
    if blur <= 0.0 {
        return if signed_distance <= 0.0 { 1.0 } else { 0.0 };
    }
    let t = (0.5 - signed_distance / (2.0 * blur)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Pre-rendered shadow pieces for one (corner radius, blur) pair.
pub struct ShadowTemplate {
    radius: i32,
    blur: i32,
    /// `size` x `size` alpha mask of the top-left corner of the shadow.
    corner: Vec<u8>,
    /// Alpha across an edge, from the outer border inwards (`size` values).
    edge: Vec<u8>,
    size: i32,
}

impl ShadowTemplate {
    pub fn new(radius: i32, blur: i32) -> ShadowTemplate {
        let (radius, blur) = (radius.max(0), blur.max(0));
        // The template reaches `blur` pixels inside the shape, where the
        // shadow becomes fully opaque.
        let size = (radius + 2 * blur).max(1);
        let (r, b) = (radius as f32, blur as f32);
        let c = (blur + radius) as f32; // corner circle centre, both axes
        let mut corner = alloc::vec![0u8; (size * size) as usize];
        for y in 0..size {
            for x in 0..size {
                // Rounded-rectangle signed distance in the corner quadrant.
                let qx = c - (x as f32 + 0.5);
                let qy = c - (y as f32 + 0.5);
                let (mx, my) = (qx.max(0.0), qy.max(0.0));
                let sd = (mx * mx + my * my).sqrt() + qx.max(qy).min(0.0) - r;
                corner[(y * size + x) as usize] = (falloff(sd, b) * 255.0 + 0.5) as u8;
            }
        }
        let edge = (0..size).map(|i| (falloff(b - (i as f32 + 0.5), b) * 255.0 + 0.5) as u8).collect();
        ShadowTemplate { radius, blur, corner, edge, size }
    }

    pub fn radius(&self) -> i32 {
        self.radius
    }

    pub fn blur(&self) -> i32 {
        self.blur
    }

    /// Draws the shadow of the rounded rectangle `r` (it extends `blur`
    /// pixels beyond `r`). With `fill_interior` false the part well inside
    /// `r` is skipped, which is correct under an opaque window.
    ///
    /// Only what lies in the canvas's clip is drawn, row by row: the corners
    /// (the template's, mirrored), the edges between them and the interior.
    pub fn draw(&self, c: &mut Canvas, r: Rect, color: Color, fill_interior: bool) {
        let px = color.premul();
        let outer = r.inflate(self.blur);
        let s = self.size.min(outer.w / 2).min(outer.h / 2);
        let visible = c.device(outer);
        if s <= 0 || px == 0 || visible.is_empty() {
            return;
        }
        c.touch(visible);
        let (x0, y0) = c.to_device(outer.x, outer.y);
        let (x1, y1) = (x0 + outer.w, y0 + outer.h);
        // The columns of the left corner or edge, of what is between, and of
        // the right corner or edge, as far as they show.
        let part = |a: i32, b: i32| (a.max(visible.x), b.min(visible.right()));
        let (left, middle, right) = (part(x0, x0 + s), part(x0 + s, x1 - s), part(x1 - s, x1));
        let stride = self.size as usize;
        for y in visible.y..visible.bottom() {
            let row = c.device_row(y, visible.x, visible.right());
            let at = |x: i32| (x - visible.x) as usize;
            // The template's row for a row of the top or the bottom corners.
            let corner_row = if y - y0 < s {
                Some(y - y0)
            } else if y1 - 1 - y < s {
                Some(y1 - 1 - y)
            } else {
                None
            };
            match corner_row {
                Some(ty) => {
                    let corner = &self.corner[ty as usize * stride..];
                    for x in left.0..left.1 {
                        blend_cov(&mut row[at(x)], px, corner[(x - x0) as usize] as u32);
                        keep_scalar();
                    }
                    let a = self.edge[ty as usize] as u32;
                    if a > 0 && middle.1 > middle.0 {
                        blend_run(&mut row[at(middle.0)..at(middle.1)], scale(px, a));
                    }
                    for x in right.0..right.1 {
                        blend_cov(&mut row[at(x)], px, corner[(x1 - 1 - x) as usize] as u32);
                        keep_scalar();
                    }
                }
                None => {
                    for x in left.0..left.1 {
                        blend_cov(&mut row[at(x)], px, self.edge[(x - x0) as usize] as u32);
                        keep_scalar();
                    }
                    if fill_interior && middle.1 > middle.0 {
                        blend_run(&mut row[at(middle.0)..at(middle.1)], px);
                    }
                    for x in right.0..right.1 {
                        blend_cov(&mut row[at(x)], px, self.edge[(x1 - 1 - x) as usize] as u32);
                        keep_scalar();
                    }
                }
            }
        }
    }
}

/// A blurred alpha silhouette of `src` (for shadows under icons and text).
pub fn silhouette_shadow(src: &Bitmap, blur: i32) -> Bitmap {
    let pad = blur * 2;
    let mut b = Bitmap::new(src.width + 2 * pad, src.height + 2 * pad);
    for y in 0..src.height {
        for x in 0..src.width {
            let a = src.get(x, y) >> 24;
            b.pixels[((y + pad) * b.width + x + pad) as usize] = a << 24;
        }
    }
    b.blur(blur.max(1) / 2 + 1, 3);
    b
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/gfx/shadow/tests.rs"]
mod tests;
