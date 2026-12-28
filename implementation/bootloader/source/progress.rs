// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How far the loader is with reading the system image, as the screen shows
//! it where that takes a while: a thin line in the splash's colours, across
//! the middle of where its ring will be, that fills from the left.
//!
//! The image holds the whole system, the models of speech included: a slow
//! USB stick takes the better part of a minute over it, and a screen that is
//! black for so long looks like a computer that has stopped. The line comes
//! once reading has taken a second, if by its end it will have taken two or
//! more: with a quick drive the screen stays black, and no line comes only
//! to go. Once the image is read it goes, and the splash fades in from
//! black.
//!
//! A real PC's framebuffer is often uncached, where every store takes its
//! time. The line is a few hundred pixels, painted once; each piece of the
//! image that is read then changes the few it adds to what is filled.

use core::ops::Range;

use bootinfo::{Framebuffer, PixelFormat};

/// The line's colours (`0xRRGGBB`), the splash's: its tagline's for what
/// has been read, and for the rest its background's at the bottom of the
/// screen.
const READ: u32 = 0xA3_AECB;
const UNREAD: u32 = 0x12_1A35;
const BLACK: u32 = 0;

/// How far reading a file is, on the screen.
///
/// What this paints goes to a function that is given each pixel's place in
/// the framebuffer, counted in pixels from the first, and its value.
pub struct Progress {
    /// The line: the place of its first pixel, and its size.
    first: usize,
    width: u32,
    height: u32,
    /// From a pixel to the one below it.
    stride: usize,
    format: PixelFormat,
    /// When reading started, once it has, and how long a second is.
    start: Option<u64>,
    second: u64,
    /// How much of the line's width is filled, while it is on the screen.
    filled: Option<u32>,
}

impl Progress {
    /// A file is to be read, and `screen` to show how far that is; without a
    /// framebuffer, nothing is ever painted. Times are readings of a counter
    /// that has `millisecond` ticks in a millisecond.
    pub fn new(screen: &Framebuffer, millisecond: u64) -> Progress {
        let (w, h) = if screen.phys_base == 0 { (0, 0) } else { (screen.width, screen.height) };
        // As wide as the splash's ring, and centred where that is
        // (`splash::Ring::place`).
        let width = (2 * (h / 12).clamp(28, 96)).min(w);
        let height = (width / 64).max(2).min(h);
        let (x, y) = ((w - width) / 2, h / 2 - h / 16 - height / 2);
        let stride = screen.stride as usize;
        Progress {
            first: y as usize * stride + x as usize,
            width,
            height,
            stride,
            format: screen.format,
            start: None,
            second: millisecond.saturating_mul(1000),
            filled: None,
        }
    }

    /// `done` bytes of the file's `size` have been read by `now`: paints
    /// what that changes on the screen. The first call, before any has been
    /// read, starts the clock: finding memory for a large file takes a while
    /// too, and says nothing of the drive.
    pub fn update(&mut self, done: u64, size: u64, now: u64, paint: &mut impl FnMut(usize, u32)) {
        let elapsed = now.saturating_sub(*self.start.get_or_insert(now));
        // In 128 bits, where the product of any two of them fits.
        let [done, size, elapsed, second] = [done.min(size), size, elapsed, self.second].map(u128::from);
        let filled = (u128::from(self.width) * done / size.max(1)) as u32;
        match self.filled {
            Some(before) => self.fill(before..filled, READ, paint),
            // At the rate so far, reading all of it takes
            // `elapsed * size / done`: two seconds or more.
            None if done < size && elapsed >= second && elapsed * size / 2 >= second * done => {
                self.fill(0..filled, READ, paint);
                self.fill(filled..self.width, UNREAD, paint);
            }
            None => return,
        }
        self.filled = Some(filled);
    }

    /// Reading has ended: paints the line black, if it is on the screen.
    pub fn clear(&mut self, paint: &mut impl FnMut(usize, u32)) {
        if self.filled.take().is_some() {
            self.fill(0..self.width, BLACK, paint);
        }
    }

    /// Paints `columns` of the line in `colour`.
    fn fill(&self, columns: Range<u32>, colour: u32, paint: &mut impl FnMut(usize, u32)) {
        let pixel = match self.format {
            PixelFormat::Bgrx => colour,
            PixelFormat::Rgbx => colour.swap_bytes() >> 8,
        };
        for row in 0..self.height as usize {
            for column in columns.clone() {
                paint(self.first + row * self.stride + column as usize, pixel);
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../verification/unit/bootloader/progress/tests.rs"]
mod tests;
