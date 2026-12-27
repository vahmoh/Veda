// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gl::soft::ops`.

use super::*;
use crate::backend::{Backend, ResourceDesc, Target};
use crate::soft::Serial;
use alloc::boxed::Box;
use alloc::vec;

/// A blit's result, pixel by pixel as OpenGL ES defines nearest
/// filtering (and as the general path computes it): the source texel
/// under each destination pixel's centre, if there is one.
fn reference(src: &[u8], (sw, sh): (i32, i32), dst: &mut [u8], dw: i32, s: [i32; 4], d: [i32; 4]) {
    let [sx0, sy0, sx1, sy1] = s.map(|v| v as f32);
    let [dx0, dy0, dx1, dy1] = d;
    let (w, h) = ((i64::from(dx1) - i64::from(dx0)) as f32, (i64::from(dy1) - i64::from(dy0)) as f32);
    for y in dy0.min(dy1).max(0)..dy0.max(dy1).min(dst.len() as i32 / 4 / dw) {
        for x in dx0.min(dx1).max(0)..dx0.max(dx1).min(dw) {
            let fx = sx0 + ((x as f32 + 0.5) - dx0 as f32) * (sx1 - sx0) / w;
            let fy = sy0 + ((y as f32 + 0.5) - dy0 as f32) * (sy1 - sy0) / h;
            let (i, j) = (libm::floorf(fx) as i32, libm::floorf(fy) as i32);
            if i >= 0 && j >= 0 && i < sw && j < sh {
                let (o, p) = (((y * dw + x) * 4) as usize, ((j * sw + i) * 4) as usize);
                dst[o..o + 4].copy_from_slice(&src[p..p + 4]);
            }
        }
    }
}

#[test]
fn texels_copied_as_they_are_land_where_nearest_filtering_puts_them() {
    let mut b = SoftBackend::new(Box::new(Serial));
    let image = |b: &mut SoftBackend, w, h| {
        let desc = ResourceDesc {
            target: Target::Texture2D,
            format: Format::Rgba8Unorm,
            width: w,
            height: h,
            depth: 1,
            levels: 1,
            samples: 0,
        };
        b.create_resource(&desc).unwrap()
    };
    let (sw, sh, dw, dh) = (13, 9, 11, 10);
    let (s, d) = (image(&mut b, sw as u32, sh as u32), image(&mut b, dw as u32, dh as u32));
    let texels: Vec<u8> = (0..sw * sh * 4).map(|k| (k * 37 % 251) as u8).collect();
    b.write(s, 0, Region::new(0, 0, 0, sw as u32, sh as u32, 1), &texels, sw as usize * 4, texels.len());
    let fb = |id, width, height| {
        let mut f = Framebuffer { width, height, ..Framebuffer::default() };
        f.colors[0] = Some(Surface { resource: id, level: 0, layer: 0 });
        f.draw_buffers[0] = Some(0);
        f
    };
    let rects = [
        ([0, 0, 13, 9], [0, 0, 13, 9]),
        ([2, 1, 9, 8], [-3, 2, 4, 9]),
        ([-4, -2, 20, 12], [1, 1, 25, 15]),
        ([9, 8, 2, 1], [0, 0, 7, 7]),
        ([0, 0, 13, 9], [10, 9, 0, 0]),
        ([1, 1, 4, 4], [0, 0, 11, 10]),
        ([0, 0, 12, 8], [3, 2, 6, 4]),
    ];
    for (src_rect, dst_rect) in rects {
        let zero = vec![0u8; (dw * dh * 4) as usize];
        b.write(d, 0, Region::new(0, 0, 0, dw as u32, dh as u32, 1), &zero, dw as usize * 4, zero.len());
        let blit = Blit {
            src: fb(s, sw as u32, sh as u32),
            src_color: Some(0),
            dst: fb(d, dw as u32, dh as u32),
            src_rect,
            dst_rect,
            color: true,
            depth: false,
            stencil: false,
            filter: Filter::Nearest,
            scissor: None,
        };
        super::blit(&mut b, &blit);
        let mut got = vec![0u8; zero.len()];
        b.read(d, 0, Region::new(0, 0, 0, dw as u32, dh as u32, 1), &mut got, dw as usize * 4, zero.len()).unwrap();
        let mut want = zero.clone();
        reference(&texels, (sw, sh), &mut want, dw, src_rect, dst_rect);
        assert_eq!(got, want, "{src_rect:?} to {dst_rect:?}");
    }
}
