// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::texgen`.

use super::*;

#[test]
fn billboards_are_painted() {
    let boards = billboards(256);
    assert_eq!(boards.len(), 4);
    for (k, b) in boards.iter().enumerate() {
        assert_eq!((b.w, b.h, b.data.len()), (256, 128, 256 * 128 * 4));
        // Lettering: many levels of brightness, not a flat colour.
        let mut seen = [false; 16];
        for px in b.data.chunks(4) {
            seen[(px[0] as usize + px[1] as usize + px[2] as usize) / 48] = true;
        }
        assert!(seen.iter().filter(|&&s| s).count() >= 4, "billboard {k} is flat");
        if let Ok(dir) = std::env::var("INTERCEPTOR_SIGNS") {
            let px: Vec<u32> = b
                .data
                .chunks(4)
                .map(|c| 0xFF00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32)
                .collect();
            let image = image::Image { width: b.w as u32, height: b.h as u32, pixels: px };
            std::fs::write(alloc::format!("{dir}/board-{k}.png"), image::encode_png(&image).unwrap()).unwrap();
        }
    }
}

#[test]
fn noise_tiles() {
    let size = 64;
    for y in 0..size {
        // The left column continues from the right one.
        let a = fbm(0, y, size, 4, 4, 0.5, 9);
        let b = fbm(size, y, size, 4, 4, 0.5, 9);
        assert!((a - b).abs() < 1e-5);
    }
    let (d0, h0) = worley(0, 5, size, 8, 3);
    let (d1, h1) = worley(size, 5, size, 8, 3);
    assert!((d0 - d1).abs() < 1e-4 && h0 == h1);
}

#[test]
fn textures_have_their_sizes() {
    assert_eq!(asphalt(64).data.len(), 64 * 64 * 4);
    assert_eq!(surfaces(32).len(), crate::roadmesh::material::COUNT);
    assert_eq!(ground(32).len(), 4);
    let r = ripples(32);
    // Normals point up, mostly.
    assert!(r.data.chunks(4).all(|t| t[2] > 128));
}
