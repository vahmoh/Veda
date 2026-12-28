// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gfx::canvas`.

extern crate std;

use alloc::vec;

use super::*;

#[test]
fn raw_pixels_are_copied_and_clipped() {
    let src: Vec<u32> = (0..6 * 4).map(|i| 0xFF00_0000 | i).collect();
    let mut dst = vec![0u32; 8 * 5];
    let mut c = Canvas::new(&mut dst, 8, 5, 8);
    // 4 x 3 of the 6-wide source, its top-left at (6, 3): clipped to 2 x 2.
    // SAFETY: `src` holds 4 rows of 6 pixels.
    unsafe { c.blit_raw(src.as_ptr(), 6, 4, 3, 6, 3) };
    drop(c);
    assert_eq!(&dst[3 * 8 + 6..3 * 8 + 8], &[0xFF00_0000, 0xFF00_0001]);
    assert_eq!(&dst[4 * 8 + 6..4 * 8 + 8], &[0xFF00_0006, 0xFF00_0007]);
    assert_eq!(dst.iter().filter(|&&p| p != 0).count(), 4);
}

#[test]
fn raw_pixels_scale_like_bitmaps() {
    let mut b = Bitmap::new(5, 3);
    for (i, p) in b.pixels.iter_mut().enumerate() {
        *p = 0xFF00_0000 | (i as u32 * 0x0A0B0C);
    }
    let dst = Rect::new(1, 1, 13, 7);
    for filter in [Filter::Nearest, Filter::Bilinear] {
        let (mut a, mut r) = (vec![0u32; 16 * 10], vec![0u32; 16 * 10]);
        Canvas::new(&mut a, 16, 10, 16).draw_bitmap_scaled(&b, dst, filter, 255);
        // SAFETY: the bitmap holds 3 rows of 5 pixels.
        unsafe { Canvas::new(&mut r, 16, 10, 16).draw_raw_scaled(b.pixels.as_ptr(), 5, 5, 3, dst, filter) };
        assert_eq!(a, r, "{filter:?}");
    }
}

/// A shape with curves, overlaps and edges at every angle.
fn shape() -> Path {
    let mut p = Path::new();
    p.circle(37.3, 29.6, 21.4);
    p.rounded_rect(8.5, 40.25, 70.0, 22.0, [9.0, 3.0, 12.0, 0.0]);
    p.move_to(70.0, 2.0);
    p.cubic_to(95.0, 30.0, 10.0, 90.0, 60.0, 75.0);
    p
}

/// The pixels of a 96 x 80 canvas, cleared to a pattern, after `draw`.
fn drawn(draw: impl FnOnce(&mut Canvas)) -> Vec<u32> {
    let mut pixels: Vec<u32> = (0..96 * 80u32).map(|i| 0xFF00_0000 | (i.wrapping_mul(2_654_435_761) >> 8)).collect();
    draw(&mut Canvas::new(&mut pixels, 96, 80, 96));
    pixels
}

#[test]
fn paths_drawn_in_a_clip_match_the_unclipped_drawing_there() {
    let color = Color::rgba(250, 120, 30, 200);
    let style = StrokeStyle::new(3.5);
    let whole_fill = drawn(|c| c.fill_path(&shape(), color, FillRule::NonZero));
    let whole_stroke = drawn(|c| c.stroke_path(&shape(), &style, color));
    let untouched = drawn(|_| {});
    for clip in [Rect::new(0, 0, 96, 80), Rect::new(13, 7, 30, 21), Rect::new(50, 33, 46, 47), Rect::new(70, 0, 5, 80)]
    {
        for (whole, stroke) in [(&whole_fill, false), (&whole_stroke, true)] {
            // Through a translated origin too: what is drawn must not move.
            let got = drawn(|c| {
                c.translate(5, -3);
                c.clip_to(clip.translate(-5, 3));
                let t = Transform::translate(-5.0, 3.0);
                if stroke {
                    c.stroke_path_transformed(&shape(), &style, &t, color);
                } else {
                    c.fill_path_transformed(&shape(), &t, color, FillRule::NonZero);
                }
            });
            for (i, (&g, (&w, &u))) in got.iter().zip(whole.iter().zip(&untouched)).enumerate() {
                let (x, y) = (i as i32 % 96, i as i32 / 96);
                if !clip.contains(x, y) {
                    assert_eq!(g, u, "clip {clip:?} stroke {stroke}: ({x}, {y}) is outside");
                    continue;
                }
                // Where an edge crosses the clip's border, it is cut there
                // in floating point: the coverage may round differently.
                for s in [0, 8, 16, 24] {
                    let (a, b) = ((g >> s) & 0xFF, (w >> s) & 0xFF);
                    assert!(a.abs_diff(b) <= 2, "clip {clip:?} stroke {stroke} at ({x}, {y}): {g:08x} {w:08x}");
                }
            }
        }
    }
}

#[test]
fn a_lent_cache_keeps_the_rasterizer_and_the_shadows() {
    let mut cache = DrawCache::new();
    let mut a = vec![0u32; 64 * 64];
    let mut b = vec![0u32; 64 * 64];
    for pixels in [&mut a, &mut b] {
        let mut c = Canvas::with_cache(pixels, 64, 64, 64, &mut cache);
        c.fill_path(&shape(), Color::WHITE, FillRule::NonZero);
        c.draw_shadow(Rect::new(10, 10, 30, 20), 6, 8, Color::BLACK);
        c.draw_shadow(Rect::new(20, 20, 30, 20), 6, 8, Color::BLACK);
    }
    assert_eq!(a, b);
    // One template, kept from the first shadow to the last.
    assert_eq!(cache.shadows.len(), 1);
    let mut c = Canvas::with_cache(&mut a, 64, 64, 64, &mut cache);
    for blur in 0..12 {
        c.draw_shadow(Rect::new(10, 10, 30, 20), 4, blur, Color::BLACK);
    }
    // Huge ones are not kept.
    c.draw_shadow(Rect::new(10, 10, 30, 20), 100, 100, Color::BLACK);
    drop(c);
    assert_eq!(cache.shadows.len(), SHADOWS_KEPT);
    assert_eq!((cache.shadows[0].radius(), cache.shadows[0].blur()), (4, 11));
}

/// How much of pixel (x, y) of a `w` x `h` picture at the origin its
/// rounded corners leave: each corner's square, as many pixels wide and
/// high as its radius rounded up, is covered by the corner's circle.
fn reference_cover(x: i32, y: i32, w: i32, h: i32, [tl, tr, br, bl]: [f32; 4]) -> u32 {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let square = |r: f32, left: bool, top: bool| {
        let n = r.ceil() as i32;
        (if left { x < n } else { x >= w - n }) && (if top { y < n } else { y >= h - n })
    };
    let cover = |r: f32, cx: f32, cy: f32| disc_coverage(((px - cx).powi(2) + (py - cy).powi(2)).sqrt(), r);
    let (w, h) = (w as f32, h as f32);
    if square(tl, true, true) {
        cover(tl, tl, tl)
    } else if square(bl, true, false) {
        cover(bl, bl, h - bl)
    } else if square(tr, false, true) {
        cover(tr, w - tr, tr)
    } else if square(br, false, false) {
        cover(br, w - br, h - br)
    } else {
        255
    }
}

#[test]
fn rounded_pictures_match_rounded_rectangles() {
    // One colour: the same as a rounded rectangle of it, corner for corner.
    let colour = 0xFF33_6699u32;
    let flat = Bitmap::filled(40, 30, colour);
    for clip in [Rect::new(0, 0, 96, 80), Rect::new(12, 9, 9, 40), Rect::new(30, 20, 40, 40)] {
        for radius in [0.0f32, 1.5, 6.0, 15.0, 40.0] {
            let rect = drawn(|c| {
                c.clip_to(clip);
                c.fill_rounded_rect(Rect::new(9, 7, 40, 30), radius, Color(colour));
            });
            for picture in [flat.picture(), flat.picture().opaque()] {
                let pic = drawn(|c| {
                    c.clip_to(clip);
                    c.draw_rounded_picture(picture, 9, 7, [radius; 4], 255);
                });
                assert_eq!(pic, rect, "clip {clip:?} radius {radius}");
            }
        }
    }
    // Each corner its own, over a picture of many colours.
    let mut varied = Bitmap::new(23, 17);
    for (i, p) in varied.pixels.iter_mut().enumerate() {
        *p = 0xFF00_0000 | (i as u32 * 0x01_0305);
    }
    let radii = [0.0, 3.5, 8.0, 5.0];
    let under = 0xFF20_2020u32;
    let mut out = vec![under; 23 * 17];
    Canvas::new(&mut out, 23, 17, 23).draw_rounded_picture(varied.picture().opaque(), 0, 0, radii, 255);
    for y in 0..17 {
        for x in 0..23 {
            let s = varied.pixels[(y * 23 + x) as usize];
            let cov = reference_cover(x, y, 23, 17, radii);
            let want = if cov >= 255 { s } else { over(scale(s, cov), under) };
            assert_eq!(out[(y * 23 + x) as usize], want, "({x}, {y})");
        }
    }
    // Faded, and with a picture whose rows are further apart than wide.
    let wide: Vec<u32> = (0..10 * 4).map(|i| if i % 10 < 6 { 0xFFFF_FFFF } else { 0x1234_5678 }).collect();
    let picture = Picture::new(&wide, 6, 4, 10).unwrap().opaque();
    let mut out = vec![0xFF00_0000u32; 6 * 4];
    Canvas::new(&mut out, 6, 4, 6).draw_rounded_picture(picture, 0, 0, [0.0; 4], 128);
    assert!(out.iter().all(|&p| p == 0xFF80_8080), "{out:08x?}");
    assert!(Picture::new(&wide, 6, 5, 10).is_none(), "five rows do not fit");
    assert!(Picture::new(&wide, 11, 1, 10).is_none(), "rows wider than their stride");
}

#[test]
fn shapes_far_out_of_range_draw_nothing_and_do_not_overflow() {
    let untouched = drawn(|_| {});
    let got = drawn(|c| {
        c.fill_circle(1e20, 5.0, 3.0, Color::WHITE);
        c.fill_circle(5.0, 5.0, f32::INFINITY, Color::rgba(0, 0, 0, 0));
        c.fill_circle(f32::NAN, 5.0, 3.0, Color::WHITE);
        c.fill_mask(3, 3, 4, 4, &[255; 15], Color::WHITE);
    });
    assert_eq!(got, untouched);
    let full = drawn(|c| c.fill_circle(5.0, 5.0, f32::INFINITY, Color::WHITE));
    assert!(full.iter().all(|&p| p == 0xFFFF_FFFF));
}
