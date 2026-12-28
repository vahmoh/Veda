// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videogen::yuv`.

use super::*;

const KR: f64 = 0.2126;
const KB: f64 = 0.0722;
const KG: f64 = 1.0 - KR - KB;

/// The conversion in floating point.
fn reference(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let y = KR * r + KG * g + KB * b;
    let cb = (b - y) / (2.0 * (1.0 - KB));
    let cr = (r - y) / (2.0 * (1.0 - KR));
    (16.0 + 219.0 * y / 255.0, 128.0 + 224.0 * cb / 255.0, 128.0 + 224.0 * cr / 255.0)
}

fn solid(p: u32) -> (u8, u8, u8) {
    let yuv = from_rgb(&[p; 4], 2, 2);
    (yuv.y[0], yuv.u[0], yuv.v[0])
}

#[test]
fn the_coefficients_are_the_rounded_formula() {
    let scale = (1 << SHIFT) as f64;
    let near = |fixed: i32, exact: f64| (fixed as f64 - exact * scale).abs() <= 1.0;
    let (ys, cs) = (219.0 / 255.0, 224.0 / 255.0);
    assert!(near(YR, KR * ys) && near(YG, KG * ys) && near(YB, KB * ys));
    assert!(near(UR, -KR / (2.0 * (1.0 - KB)) * cs) && near(UG, -KG / (2.0 * (1.0 - KB)) * cs));
    assert!(near(UB, 0.5 * cs) && near(VR, 0.5 * cs));
    assert!(near(VG, -KG / (2.0 * (1.0 - KR)) * cs) && near(VB, -KB / (2.0 * (1.0 - KR)) * cs));
    // Greys have no colour.
    assert_eq!(UR + UG + UB, 0);
    assert_eq!(VR + VG + VB, 0);
}

#[test]
fn white_black_and_the_primaries() {
    assert_eq!(solid(0xFFFF_FFFF), (235, 128, 128));
    assert_eq!(solid(0xFF00_0000), (16, 128, 128));
    // The usual BT.709 limited-range values.
    assert_eq!(solid(0xFFFF_0000), (63, 102, 240));
    assert_eq!(solid(0xFF00_FF00), (173, 42, 26));
    assert_eq!(solid(0xFF00_00FF), (32, 240, 118));
    assert_eq!(solid(0xFFFF_FF00), (219, 16, 138));
    assert_eq!(solid(0xFF00_FFFF), (188, 154, 16));
    assert_eq!(solid(0xFFFF_00FF), (78, 214, 230));
}

#[test]
fn the_75_percent_bars() {
    // 191 of 255 is 75%: white bars are 180, and chroma stays within
    // the range the bars are made for.
    assert_eq!(solid(0xFFBF_BFBF), (180, 128, 128));
    assert_eq!(solid(0xFFBF_BF00), (168, 44, 136));
    assert_eq!(solid(0xFF00_BFBF), (145, 147, 44));
    assert_eq!(solid(0xFF00_BF00), (133, 63, 52));
    assert_eq!(solid(0xFFBF_00BF), (63, 193, 204));
    assert_eq!(solid(0xFFBF_0000), (51, 109, 212));
    assert_eq!(solid(0xFF00_00BF), (28, 212, 120));
}

#[test]
fn greys_are_monotonic_and_colourless() {
    let mut last = 0;
    for v in 0..=255u32 {
        let (y, u, w) = solid(0xFF00_0000 | v << 16 | v << 8 | v);
        assert!(y >= last && (16..=235).contains(&y), "{v}");
        assert_eq!((u, w), (128, 128), "{v}");
        last = y;
    }
}

#[test]
fn fixed_point_rounds_like_the_formula() {
    let mut s = 0x1234_5678u32;
    let mut off = 0;
    for _ in 0..100_000 {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        let p = s | 0xFF00_0000;
        let (r, g, b) = channels(p);
        let (ry, ru, rv) = reference(r as f64, g as f64, b as f64);
        let (y, u, v) = solid(p);
        for (got, want) in [(y, ry), (u, ru), (v, rv)] {
            let d = (got as f64 - want).abs();
            assert!(d <= 0.505, "{p:08x}: {got} for {want}");
            if (got as f64 - want.round()).abs() > 0.0 {
                off += 1;
            }
        }
    }
    // Only values within a hair of .5 may round the other way.
    assert!(off < 300, "{off} values rounded differently");
}

#[test]
fn chroma_is_the_average_of_each_block() {
    // Red and blue halves: the chroma of the average (purple).
    let pixels = [0xFFFF_0000, 0xFF00_00FF, 0xFFFF_0000, 0xFF00_00FF];
    let yuv = from_rgb(&pixels, 2, 2);
    assert_eq!(yuv.y, [63, 32, 63, 32]);
    let (_, ru, rv) = reference(127.5, 0.0, 127.5);
    assert_eq!((yuv.u[0], yuv.v[0]), (ru.round() as u8, rv.round() as u8));
}

#[test]
fn odd_sizes_repeat_the_edge() {
    let mut pixels = vec![0xFF00_0000; 3 * 3];
    pixels[2] = 0xFFFF_FFFF;
    pixels[8] = 0xFF00_00FF;
    let yuv = from_rgb(&pixels, 3, 3);
    assert_eq!((yuv.y.len(), yuv.u.len(), yuv.v.len()), (9, 4, 4));
    assert_eq!(yuv.chroma_size(), (2, 2));
    // The right column's top block is white over black, twice.
    assert_eq!(yuv.u[1], 128);
    // The bottom right block is one blue pixel, four times.
    assert_eq!((yuv.u[3], yuv.v[3]), (240, 118));
}

#[test]
fn previews_come_back_close() {
    // Gentle gradients: four pixels share their chroma.
    let pixels: Vec<u32> =
        (0..64u32).map(|i| 0xFF00_0000 | (40 + i % 8 * 8) << 16 | (40 + i / 8 * 8) << 8 | 0x40).collect();
    let back = to_rgb(&from_rgb(&pixels, 8, 8));
    for (a, b) in pixels.iter().zip(&back) {
        let (ar, ag, ab) = channels(*a);
        let (br, bg, bb) = channels(*b);
        assert!((ar - br).abs() <= 8 && (ag - bg).abs() <= 8 && (ab - bb).abs() <= 8, "{a:08x} {b:08x}");
    }
}
