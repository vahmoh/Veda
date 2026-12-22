// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How loud the whole echo can be at the most, whatever a filter knows of it:
//! the microphone tells. If it has never been louder than so much after a
//! sound like this one, neither has the echo.
//!
//! This is what there is to go by before the filter has learnt the echo, or
//! where there is none to learn (the user wears headphones): someone who
//! speaks louder than that is no echo.

use alloc::vec;
use alloc::vec::Vec;

use super::left::BANDS;
use super::smoothing;

/// Time constants, in seconds: of the powers that are compared, and of their
/// mean over the far end's sounds.
const SMOOTH_S: f32 = 0.06;
const MEAN_S: f32 = 1.0;
/// The far end has to have sounded for so long (in seconds) before anything is
/// said.
const SURE_S: f32 = 1.0;
/// The least ratio over this many windows of so many seconds of sound counts:
/// someone who talks makes it larger for as long, and so does a loudspeaker
/// that is turned up.
const WINDOWS: usize = 3;
const WINDOW_S: f32 = 4.0;

type Bands = [f32; BANDS];

/// These powers are more than silence.
fn sounds(powers: &Bands, floor: f32) -> bool {
    powers.iter().sum::<f32>() > floor
}

pub(super) struct Most {
    /// The far end's smoothed power in each of the last blocks, as many as its
    /// echo may take; where the next goes (the oldest); and for how many
    /// blocks it has been silent, up to as many.
    far: Vec<Bands>,
    next: usize,
    quiet: usize,
    x: Bands,
    /// The microphone's smoothed power, and the most it was in this stretch of
    /// as many blocks and the one before.
    d: Bands,
    loudest: [Bands; 2],
    /// Blocks in this stretch.
    stretch: usize,
    /// Means over the far end's sounds: how loud they were, and how loud the
    /// microphone was at the most while their echo could come.
    of: Bands,
    after: Bands,
    /// The least of the second to the first, in this window and the ones
    /// before; blocks of sound in this window, and in all.
    least: [Bands; WINDOWS],
    window: u32,
    heard: u32,
    // Per-block coefficients.
    c_smooth: f32,
    c_mean: f32,
    window_blocks: u32,
    sure_blocks: u32,
    /// The far end's power below which it is silent.
    floor: f32,
}

impl Most {
    /// `span`: how many blocks after the far end's sound its echo may come;
    /// `floor`: its power below which there is no sound.
    pub(super) fn new(rate: u32, block: usize, span: usize, floor: f32) -> Most {
        let per_second = rate as f32 / block as f32;
        let mut most = Most {
            far: vec![[0.0; BANDS]; span],
            next: 0,
            quiet: 0,
            x: [0.0; BANDS],
            d: [0.0; BANDS],
            loudest: [[0.0; BANDS]; 2],
            stretch: 0,
            of: [0.0; BANDS],
            after: [0.0; BANDS],
            least: [[0.0; BANDS]; WINDOWS],
            window: 0,
            heard: 0,
            c_smooth: smoothing(block, rate, SMOOTH_S),
            c_mean: smoothing(block, rate, MEAN_S),
            window_blocks: (WINDOW_S * per_second) as u32,
            sure_blocks: (SURE_S * per_second) as u32,
            floor,
        };
        most.reset();
        most
    }

    pub(super) fn reset(&mut self) {
        self.quiet = 0;
        self.rest();
        self.d = [0.0; BANDS];
        self.loudest = [[0.0; BANDS]; 2];
        self.of = [0.0; BANDS];
        self.after = [0.0; BANDS];
        self.least = [[f32::MAX; BANDS]; WINDOWS];
        self.window = 0;
        self.heard = 0;
    }

    /// Nothing has played for so long that no echo is left.
    pub(super) fn rest(&mut self) {
        if !self.silent() {
            self.far.fill([0.0; BANDS]);
            self.quiet = self.far.len();
            self.x = [0.0; BANDS];
        }
    }

    /// Takes the next block's powers: the far end's, and the microphone's
    /// (`None` before it has started).
    pub(super) fn update(&mut self, x: &Bands, d: Option<&Bands>) {
        for (smooth, x) in self.x.iter_mut().zip(x) {
            *smooth += self.c_smooth * (x - *smooth);
        }
        self.quiet = if sounds(&self.x, self.floor) { 0 } else { (self.quiet + 1).min(self.far.len()) };
        // The echo of this sound has come by now, if there is one.
        let x = core::mem::replace(&mut self.far[self.next], self.x);
        self.next = (self.next + 1) % self.far.len();
        let Some(d) = d else { return };
        if self.stretch >= self.far.len() {
            self.stretch = 0;
            self.loudest = [[0.0; BANDS], self.loudest[0]];
        }
        self.stretch += 1;
        for ((smooth, loudest), d) in self.d.iter_mut().zip(&mut self.loudest[0]).zip(d) {
            *smooth += self.c_smooth * (d - *smooth);
            *loudest = loudest.max(*smooth);
        }
        if !sounds(&x, self.floor) {
            return;
        }
        for (i, x) in x.into_iter().enumerate() {
            let loudest = self.loudest[0][i].max(self.loudest[1][i]);
            self.after[i] += self.c_mean * (loudest - self.after[i]);
            self.of[i] += self.c_mean * (x - self.of[i]);
        }
        self.heard = self.heard.saturating_add(1);
        if self.heard < self.sure_blocks {
            return;
        }
        if self.window >= self.window_blocks {
            self.window = 0;
            self.least.rotate_right(1);
            self.least[0] = [f32::MAX; BANDS];
        }
        self.window += 1;
        for ((least, &after), &of) in self.least[0].iter_mut().zip(&self.after).zip(&self.of) {
            *least = least.min(after / of.max(f32::MIN_POSITIVE));
        }
    }

    /// For how many blocks the far end has been silent, up to as many as its
    /// echo may take.
    pub(super) fn quiet(&self) -> usize {
        self.quiet
    }

    /// The far end is silent, and so is any echo of it.
    pub(super) fn silent(&self) -> bool {
        self.quiet >= self.far.len()
    }

    /// The power that the echo has at the most now (`f32::MAX` before that is
    /// known).
    pub(super) fn power(&self) -> f32 {
        let band = |i: usize| {
            let ratio = self.least.iter().map(|w| w[i]).fold(f32::MAX, f32::min);
            ratio.min(1e20) * self.far.iter().map(|x| x[i]).fold(0.0, f32::max)
        };
        if self.heard < self.sure_blocks { f32::MAX } else { (0..BANDS).map(band).sum() }
    }
}
