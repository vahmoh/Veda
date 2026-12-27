// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gfx::bitmap`.

use super::*;

/// Pixels that differ in every channel.
fn varied(w: i32, h: i32) -> Bitmap {
    let mut b = Bitmap::new(w, h);
    for (i, p) in (0u32..).zip(b.pixels.iter_mut()) {
        let a = 0x80 + (i * 7 % 128);
        *p = premultiply(a << 24 | (i * 37 % 256) << 16 | (i * 11 % 256) << 8 | (i * 3 % 256));
    }
    b
}

#[test]
fn covering_scales_only_the_middle() {
    // A strip far wider than the screen: its middle, as tall as it is.
    let strip = Bitmap::filled(16384, 1, 0xff00_00ff);
    let wall = strip.cover(1920, 1080);
    assert_eq!((wall.width, wall.height, wall.pixels.len()), (1920, 1080, 1920 * 1080));
    assert!(wall.pixels.iter().all(|&p| p == 0xff00_00ff));
    // And far taller.
    let column = Bitmap::filled(1, 16384, 0xffff_0000);
    let wall = column.cover(1280, 800);
    assert_eq!((wall.width, wall.height), (1280, 800));
    assert!(wall.pixels.iter().all(|&p| p == 0xffff_0000));
    // A picture of the screen's aspect is scaled whole; one wider
    // loses as much of its left as of its right.
    let band = |x: i32| match x {
        0..10 => 0xff00_0000,
        10..30 => 0xffff_ffff,
        _ => 0xff00_ff00,
    };
    let mut b = Bitmap::new(40, 10);
    for y in 0..10 {
        for x in 0..40 {
            b.pixels[(y * 40 + x) as usize] = band(x);
        }
    }
    let c = b.cover(20, 10);
    assert_eq!((c.width, c.height), (20, 10));
    assert!(c.pixels.iter().all(|&p| p == 0xffff_ffff), "the middle of the picture");
    assert_eq!(b.cover(4, 1).pixels.len(), 4);
    assert_eq!(b.cover(0, 5).pixels.len(), 0);
}

#[test]
fn divisions_by_multiplication_are_exact() {
    for d in (1..2000u64).chain([65535, 131071, 1 << 20, (1 << 24) - 1, 1 << 24, (1 << 24) + 1, 1 << 31]) {
        let divisor = Divisor::new(d);
        for v in [0, 1, d - 1, d, d + 1, 127 * d + d / 2, 255 * d - 1, 255 * d] {
            assert_eq!(divisor.divide(v), v / d, "{v} / {d}");
        }
    }
}

#[test]
fn blurring_averages_the_window_around_each_pixel() {
    let b = varied(13, 9);
    for r in [1, 2, 5, 40] {
        let mut blurred = b.clone();
        blurred.blur(r, 1);
        // The picture's ends repeat beyond it.
        let at = |x: i32, y: i32, sh: u32| (b.pixels[(y.clamp(0, 8) * 13 + x.clamp(0, 12)) as usize] >> sh) & 0xFF;
        let div = (2 * r + 1) as u32;
        // Along the rows first, rounded down, then down the columns.
        let across = |x: i32, y: i32, sh: u32| (-r..=r).map(|i| at(x + i, y, sh)).sum::<u32>() / div;
        for y in 0..9 {
            for x in 0..13 {
                let channel = |sh: u32| (-r..=r).map(|j| across(x, (y + j).clamp(0, 8), sh)).sum::<u32>() / div;
                let want = [24, 16, 8, 0].iter().fold(0, |a, &sh| a | channel(sh) << sh);
                assert_eq!(blurred.pixels[(y * 13 + x) as usize], want, "radius {r} at ({x}, {y})");
            }
        }
    }
}

#[test]
fn downscaling_averages_blocks_of_strided_pictures() {
    let b = varied(17, 11);
    // The same pixels with eight more to a row, which must not show.
    let mut wide = vec![0xFFFF_FFFFu32; 25 * 11];
    for y in 0..11 {
        wide[y * 25..y * 25 + 17].copy_from_slice(&b.pixels[y * 17..y * 17 + 17]);
    }
    let picture = Picture::new(&wide, 17, 11, 25).unwrap();
    for (w, h) in [(17, 11), (5, 3), (16, 11), (1, 1), (8, 10)] {
        let small = downscale(picture, w, h);
        assert_eq!((small.width, small.height), (w, h));
        for y in 0..h {
            let (y0, y1) = (y * 11 / h, (y + 1) * 11 / h);
            for x in 0..w {
                let (x0, x1) = (x * 17 / w, (x + 1) * 17 / w);
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                let sum = |sh: u32| -> u32 {
                    (y0..y1)
                        .flat_map(|yy| (x0..x1).map(move |xx| (yy, xx)))
                        .map(|(yy, xx)| (b.get(xx, yy) >> sh) & 0xFF)
                        .sum()
                };
                let want = [24, 16, 8, 0].iter().fold(0, |a, &sh| a | (sum(sh) / n) << sh);
                assert_eq!(small.pixels[(y * w + x) as usize], want, "{w}x{h} at ({x}, {y})");
            }
        }
    }
    // Not larger than the picture, nor less than nothing.
    assert_eq!((downscale(picture, 40, 3).width, downscale(picture, 40, 3).height), (17, 3));
    assert!(downscale(picture, -1, 3).pixels.is_empty());
    assert!(downscale(Picture::EMPTY, 4, 4).pixels.is_empty());
}
