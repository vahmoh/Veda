// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bootloader::progress`.

use std::vec;
use std::vec::Vec;

use splash::Ring;

use super::*;

/// The counter's ticks in a millisecond, and what it says when reading the
/// file starts.
const MILLISECOND: u64 = 2_995_200;
const START: u64 = 81 * 1000 * MILLISECOND;
/// The pieces the loader reads the image in, and the image with the models
/// of speech.
const PIECE: u64 = 16 << 20;
const IMAGE: u64 = 1_700_000_000;
/// What is in the framebuffer's memory beyond the end of a row.
const BEYOND: u32 = 0xDEAD_BEEF;

/// A file that is read, and the framebuffer that shows how far it is.
struct Reading {
    screen: Framebuffer,
    pixels: Vec<u32>,
    progress: Progress,
    /// How many pixels have been painted.
    painted: usize,
}

impl Reading {
    /// It starts, on a black screen, each row of whose framebuffer is
    /// `stride` pixels.
    fn on(width: u32, height: u32, stride: u32, format: PixelFormat) -> Reading {
        let size = u64::from(stride) * u64::from(height) * 4;
        let screen = Framebuffer { phys_base: 0x8000_0000, size, width, height, stride, format };
        let row = |_| (0..stride).map(|x| if x < width { BLACK } else { BEYOND });
        let pixels = (0..height).flat_map(row).collect();
        let mut reading = Reading { screen, pixels, progress: Progress::new(&screen, MILLISECOND), painted: 0 };
        reading.update(0, IMAGE, 0);
        reading
    }

    /// `done` bytes of `size` have been read `milliseconds` after the start.
    fn update(&mut self, done: u64, size: u64, milliseconds: u64) {
        self.progress.update(done, size, START + milliseconds * MILLISECOND, &mut |at, pixel| {
            self.pixels[at] = pixel;
            self.painted += 1;
        });
    }

    fn clear(&mut self) {
        self.progress.clear(&mut |at, pixel| {
            self.pixels[at] = pixel;
            self.painted += 1;
        });
    }

    fn pixel(&self, x: u32, y: u32) -> u32 {
        self.pixels[y as usize * self.screen.stride as usize + x as usize]
    }

    /// The line on the screen: its columns and rows, and how many columns
    /// are filled, from the left; `None` if the screen is black. Nothing
    /// else is on it, and nothing was painted beyond its rows.
    fn line(&self) -> Option<(Range<u32>, Range<u32>, u32)> {
        let Framebuffer { width, height, stride, .. } = self.screen;
        assert!((0..height).all(|y| (width..stride).all(|x| self.pixel(x, y) == BEYOND)));
        let lit = |x, y| self.pixel(x, y) != BLACK;
        let rows = (0..height).filter(|&y| (0..width).any(|x| lit(x, y)));
        let (top, bottom) = (rows.clone().min()?, rows.max()? + 1);
        let columns = (0..width).filter(|&x| lit(x, top));
        let (left, right) = (columns.clone().min()?, columns.max()? + 1);
        let filled = (left..right).take_while(|&x| self.pixel(x, top) == READ).count() as u32;
        for (x, y) in (top..bottom).flat_map(|y| (0..width).map(move |x| (x, y))) {
            let expected = match x {
                _ if x < left || x >= right => BLACK,
                _ if x < left + filled => READ,
                _ => UNREAD,
            };
            assert_eq!(self.pixel(x, y), expected, "({x}, {y})");
        }
        Some((left..right, top..bottom, filled))
    }
}

/// The ends of the pieces of a file of `size` bytes.
fn pieces(size: u64) -> impl Iterator<Item = u64> {
    (1..=size.div_ceil(PIECE)).map(move |piece| (piece * PIECE).min(size))
}

#[test]
fn a_quick_drive_leaves_the_screen_black() {
    for (size, milliseconds) in
        [(IMAGE, 1), (IMAGE, 400), (IMAGE, 1100), (IMAGE, 1950), (680_000_000, 1950), (1, 60_000)]
    {
        let mut reading = Reading::on(1280, 800, 1280, PixelFormat::Bgrx);
        for done in pieces(size) {
            reading.update(done, size, milliseconds * done / size);
        }
        reading.clear();
        assert_eq!(reading.painted, 0, "{size} bytes in {milliseconds} ms");
    }
}

#[test]
fn a_slow_drive_shows_how_far_it_is_after_a_second() {
    // 30 MB/s, on a screen whose rows are longer in memory than they show.
    let mut reading = Reading::on(1366, 768, 1376, PixelFormat::Bgrx);
    let mut seen = 0;
    for done in pieces(IMAGE) {
        let milliseconds = done / 30_000;
        reading.update(done, IMAGE, milliseconds);
        let line = reading.line();
        assert_eq!(line.is_some(), milliseconds >= 1000, "after {milliseconds} ms");
        if let Some((columns, rows, filled)) = line {
            assert_eq!((columns, rows), (619..747, 335..337));
            assert_eq!(u64::from(filled), 128 * done / IMAGE);
            seen += 1;
        }
    }
    assert_eq!(seen, 101);
    assert_eq!(reading.line().map(|(.., filled)| filled), Some(128));
    // The line once, and each of its pixels once more as it was filled.
    assert!(reading.painted <= 2 * 128 * 2, "{}", reading.painted);
    reading.clear();
    assert_eq!(reading.line(), None);
    // A line that is gone is not painted over again.
    let painted = reading.painted;
    reading.clear();
    assert_eq!(reading.painted, painted);
}

/// The line stays away if it would go at once, and comes after two seconds
/// in any case: a drive may turn slow late.
#[test]
fn no_line_comes_only_to_go() {
    const HALF: u64 = IMAGE / 2;
    for (done, milliseconds, comes) in [
        (PIECE, 999, false),
        (PIECE, 1000, true),
        (HALF, 1000, true),
        (HALF + PIECE, 1000, false),
        (HALF + PIECE, 1100, true),
        (IMAGE - PIECE, 1900, false),
        (IMAGE - PIECE, 2000, true),
        (IMAGE - 1, 2000, true),
        (IMAGE, 2000, false),
        (IMAGE, 60_000, false),
    ] {
        let mut reading = Reading::on(1920, 1080, 1920, PixelFormat::Bgrx);
        reading.update(done, IMAGE, milliseconds);
        assert_eq!(reading.line().is_some(), comes, "{done} bytes in {milliseconds} ms");
    }
}

#[test]
fn the_line_is_where_the_splash_has_its_ring() {
    for (width, height, stride) in [
        (640, 480, 640),
        (800, 600, 832),
        (800, 1280, 800),
        (1024, 768, 1024),
        (1280, 800, 1280),
        (1366, 768, 1376),
        (1920, 1080, 1920),
        (1920, 1200, 2048),
        (2560, 1440, 2560),
        (3840, 2160, 3840),
        (5120, 1440, 5120),
        (7680, 4320, 7680),
    ] {
        let mut reading = Reading::on(width, height, stride, PixelFormat::Bgrx);
        reading.update(IMAGE / 4, IMAGE, 1000);
        let Some((columns, rows, filled)) = reading.line() else { panic!("{width}x{height}: no line") };
        let ring = Ring::place(width, height);
        // Across the ring, in 16ths of a pixel, and no thicker than its band.
        assert_eq!(columns.len() as i32 * 16, 2 * ring.outer, "{width}x{height}");
        assert_eq!((columns.start + columns.end) as i32 * 8, ring.cx, "{width}x{height}");
        assert!(((rows.start + rows.end) as i32 * 8 - ring.cy).abs() <= 8, "{width}x{height}: {rows:?}");
        assert!((2..=3).contains(&rows.len()), "{width}x{height}: {rows:?}");
        assert!((rows.len() as i32) * 16 < ring.outer - ring.inner, "{width}x{height}");
        assert_eq!(filled, columns.len() as u32 / 4, "{width}x{height}");
    }
    assert_eq!(UNREAD, splash::BOTTOM);
}

/// Whatever the firmware says of its screen, the line stays on it: a pixel
/// beyond its memory would be a panic here.
#[test]
fn the_line_stays_on_any_screen() {
    for height in 0..70 {
        for width in (0..70).chain([200]) {
            for stride in [width, width + 1, width + 24] {
                let mut reading = Reading::on(width, height, stride, PixelFormat::Bgrx);
                reading.update(IMAGE / 4, IMAGE, 1000);
                assert_eq!(reading.line().is_some(), width > 0 && height > 0, "{width}x{height}");
                reading.clear();
                assert_eq!(reading.line(), None, "{width}x{height}");
            }
        }
    }
    // The largest there could be.
    let most = Framebuffer {
        width: u32::MAX,
        height: u32::MAX,
        stride: u32::MAX,
        ..Reading::on(1, 1, 1, PixelFormat::Bgrx).screen
    };
    let mut progress = Progress::new(&most, 1);
    let mut painted = 0;
    for (done, now) in [(0, 0), (1, 1000)] {
        progress.update(done, 2, now, &mut |at, _| {
            assert!(at < (u32::MAX as usize).pow(2));
            painted += 1;
        });
    }
    assert_eq!(painted, 192 * 3);
}

#[test]
fn colours_are_in_the_framebuffers_order() {
    for (format, read, unread) in [(PixelFormat::Bgrx, 0xA3_AECB, 0x12_1A35), (PixelFormat::Rgbx, 0xCB_AEA3, 0x35_1A12)]
    {
        let mut reading = Reading::on(1280, 800, 1280, format);
        reading.update(IMAGE / 2, IMAGE, 1000);
        assert_eq!([574, 639, 640, 705].map(|x| reading.pixel(x, 350)), [read, read, unread, unread], "{format:?}");
        assert_eq!([573, 706].map(|x| reading.pixel(x, 350)), [BLACK; 2], "{format:?}");
    }
}

#[test]
fn nothing_is_painted_without_a_framebuffer() {
    let screen = Framebuffer { phys_base: 0, ..Reading::on(1280, 800, 1280, PixelFormat::Bgrx).screen };
    let mut progress = Progress::new(&screen, 1);
    let mut paint = |at, _| panic!("pixel {at}");
    for (done, now) in [(0, 0), (1, 1000), (2, 2000)] {
        progress.update(done, 2, now, &mut paint);
    }
    progress.clear(&mut paint);
}

/// Sizes and times that no file has and no counter reads are no reason to
/// stop the start.
#[test]
fn no_numbers_make_this_code_panic() {
    const NUMBERS: [u64; 7] = [0, 1, 1000, 1 << 32, u64::MAX / 2, u64::MAX - 1, u64::MAX];
    let screen = Reading::on(1280, 800, 1280, PixelFormat::Bgrx).screen;
    let mut pixels = vec![BLACK; 1280 * 800];
    for millisecond in NUMBERS {
        for start in NUMBERS {
            let mut progress = Progress::new(&screen, millisecond);
            progress.update(0, 1, start, &mut |at, pixel| pixels[at] = pixel);
            for (done, size, now) in
                NUMBERS.iter().flat_map(|&a| NUMBERS.iter().flat_map(move |&b| NUMBERS.map(|c| (a, b, c))))
            {
                progress.update(done, size, now, &mut |at, pixel| pixels[at] = pixel);
            }
            progress.clear(&mut |at, pixel| pixels[at] = pixel);
            assert!(pixels.iter().all(|&pixel| pixel == BLACK));
        }
    }
}
