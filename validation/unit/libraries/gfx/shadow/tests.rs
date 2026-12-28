// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gfx::shadow`.

use super::*;

/// The shadow as it was first drawn: every pixel of the corners on its
/// own, the edges as one-pixel rectangles.
fn reference(t: &ShadowTemplate, c: &mut Canvas, r: Rect, color: Color, fill_interior: bool) {
    let px = color.premul();
    let blend_at = |c: &mut Canvas, x: i32, y: i32, px: u32, cov: u32| {
        let (dx, dy) = c.to_device(x, y);
        if c.device(Rect::new(x, y, 1, 1)) == Rect::new(dx, dy, 1, 1) {
            blend_cov(&mut c.device_row(dy, dx, dx + 1)[0], px, cov);
        }
    };
    let outer = r.inflate(t.blur);
    let s = t.size.min(outer.w / 2).min(outer.h / 2);
    if s <= 0 {
        return;
    }
    let (x0, y0, x1, y1) = (outer.x, outer.y, outer.right(), outer.bottom());
    for y in 0..s {
        for x in 0..s {
            let a = t.corner[(y * t.size + x) as usize] as u32;
            blend_at(c, x0 + x, y0 + y, px, a);
            blend_at(c, x1 - 1 - x, y0 + y, px, a);
            blend_at(c, x0 + x, y1 - 1 - y, px, a);
            blend_at(c, x1 - 1 - x, y1 - 1 - y, px, a);
        }
    }
    let (inner_w, inner_h) = (outer.w - 2 * s, outer.h - 2 * s);
    for i in 0..s {
        let p = scale(px, t.edge[i as usize] as u32);
        c.fill_rect_px(Rect::new(x0 + s, y0 + i, inner_w, 1), p);
        c.fill_rect_px(Rect::new(x0 + s, y1 - 1 - i, inner_w, 1), p);
        c.fill_rect_px(Rect::new(x0 + i, y0 + s, 1, inner_h), p);
        c.fill_rect_px(Rect::new(x1 - 1 - i, y0 + s, 1, inner_h), p);
    }
    if fill_interior {
        c.fill_rect_px(Rect::new(x0 + s, y0 + s, inner_w, inner_h), px);
    }
}

#[test]
fn shadows_draw_only_their_clipped_part_and_match_the_whole() {
    let color = Color::rgba(10, 20, 40, 150);
    for (radius, blur) in [(0, 0), (6, 8), (12, 24), (3, 1), (20, 2)] {
        let t = ShadowTemplate::new(radius, blur);
        for r in
            [Rect::new(20, 15, 50, 40), Rect::new(-10, 30, 30, 30), Rect::new(40, 40, 3, 70), Rect::new(5, 5, 1, 1)]
        {
            for clip in
                [Rect::new(0, 0, 90, 80), Rect::new(7, 9, 20, 15), Rect::new(60, 0, 30, 80), Rect::new(0, 50, 90, 3)]
            {
                for fill in [true, false] {
                    let base: Vec<u32> =
                        (0..90 * 80u32).map(|i| 0xFF00_0000 | i.wrapping_mul(0x9E37_79B9) >> 8).collect();
                    let (mut want, mut got) = (base.clone(), base);
                    for (pixels, new) in [(&mut want, false), (&mut got, true)] {
                        let mut c = Canvas::new(pixels, 90, 80, 90);
                        c.translate(3, -2);
                        c.clip_to(clip.translate(-3, 2));
                        if new {
                            t.draw(&mut c, r, color, fill);
                        } else {
                            reference(&t, &mut c, r, color, fill);
                        }
                    }
                    assert!(want == got, "radius {radius} blur {blur} rect {r:?} clip {clip:?} fill {fill}");
                }
            }
        }
    }
}
