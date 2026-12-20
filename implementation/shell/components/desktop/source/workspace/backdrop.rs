// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The workspace's backdrop: the user's wallpaper, blurred as the shell's
//! surfaces have it and dimmed towards the edges, so that the workspace is
//! plainly the same place as the desktop, stepped back from. It is made
//! once for a wallpaper ([`Backdrop::picture`]) and copied each frame,
//! around the places the window system draws itself (the live pictures on
//! the stage: `shell::agentic::layout::around`). As the mode comes it is
//! the wallpaper as the desktop shows it, stepping back into that
//! ([`Backdrop::draw`]'s `back`), and what the workspace holds comes
//! forward from under it ([`Backdrop::cover`]).

use gfx::{Bitmap, Rect};
use shell::agentic::layout::around;
use ui::Ui;

use crate::Model;

/// How much of the wallpaper's light is left in the middle of the screen,
/// and at its corners (of 256).
const MIDDLE: u32 = 150;
const CORNERS: u32 = 78;
/// What it is dimmed towards: the shell's own near-black, `0xRRGGBB`.
const INK: (u32, u32, u32) = (10, 10, 16);

/// The backdrop of one wallpaper.
#[derive(Default)]
pub struct Backdrop {
    /// The wallpaper it was made for (`Model::wallpaper_generation`).
    made_for: Option<u64>,
    picture: Bitmap,
}

/// `blurred` as the backdrop: every pixel brought towards [`INK`], more
/// the further it is from the middle.
fn dim(blurred: &Bitmap) -> Bitmap {
    let (w, h) = (blurred.width.max(1), blurred.height.max(1));
    let mut out = Bitmap::new(blurred.width, blurred.height);
    // The squared distance from the middle along each axis, of 1 << 14 at
    // the edge, so that a pixel's is a sum.
    let along = |n: i32| -> Vec<u32> {
        (0..n)
            .map(|i| {
                let d = (2 * i - n).unsigned_abs() as u64;
                (((d * d) << 13) / (n as u64 * n as u64).max(1)) as u32
            })
            .collect()
    };
    let (dx, dy) = (along(w), along(h));
    for y in 0..blurred.height {
        let row = (y * blurred.width) as usize;
        for x in 0..blurred.width {
            // 0 in the middle, 1 << 14 at the corners.
            let far = dx[x as usize] + dy[y as usize];
            let keep = MIDDLE - (((MIDDLE - CORNERS) * far) >> 14);
            let p = blurred.pixels[row + x as usize];
            let mix = |c: u32, ink: u32| (c * keep + ink * (256 - keep)) >> 8;
            let (r, g, b) = (mix((p >> 16) & 0xFF, INK.0), mix((p >> 8) & 0xFF, INK.1), mix(p & 0xFF, INK.2));
            out.pixels[row + x as usize] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
        }
    }
    out
}

impl Backdrop {
    /// The backdrop's picture, as made last.
    pub fn picture(&self) -> &Bitmap {
        &self.picture
    }

    /// Paints the backdrop over the window, but for `holes`: the
    /// wallpaper stepped `back` (0: as the desktop shows it; 1: blurred
    /// and dimmed).
    pub fn draw(&mut self, ui: &mut Ui, m: &Model, holes: &[Rect], back: f32) {
        if self.made_for != Some(m.wallpaper_generation) || self.picture.width != m.wallpaper.blurred.width {
            self.picture = dim(&m.wallpaper.blurred);
            self.made_for = Some(m.wallpaper_generation);
        }
        self.cover(ui, m, holes, back, 1.0);
    }

    /// Paints the backdrop, stepped `back`, over what is drawn but for
    /// `holes`, letting `1 - opacity` of that show through.
    pub fn cover(&self, ui: &mut Ui, m: &Model, holes: &[Rect], back: f32, opacity: f32) {
        let alpha = |of: f32| (of.clamp(0.0, 1.0) * 255.0).round() as u8;
        let sharp = &m.wallpaper.image;
        for r in around(ui.rect(), holes) {
            if back >= 1.0 && opacity >= 1.0 {
                ui.canvas.blit(&self.picture, r, r.x, r.y);
                continue;
            }
            // The wallpaper itself under what it steps back into: what
            // shows of each is its share of `opacity`.
            if back < 1.0 && sharp.width == self.picture.width {
                ui.canvas.draw_bitmap_region(sharp, r, r.x, r.y, alpha(opacity));
                ui.canvas.draw_bitmap_region(&self.picture, r, r.x, r.y, alpha(back));
            } else {
                ui.canvas.draw_bitmap_region(&self.picture, r, r.x, r.y, alpha(opacity));
            }
        }
    }
}
