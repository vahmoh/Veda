// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How loud the echo may be that the main filter leaves in its error: what a
//! voice assistant needs to tell the user's voice from its own (see the
//! module documentation of [`super`]).

use super::{TINY, smoothing};

/// Bands of the comparison, from 125 Hz to 6 kHz.
const BANDS: usize = 20;
const LOWEST_HZ: f32 = 125.0;
const HIGHEST_HZ: f32 = 6_250.0;
/// Each band may also hold this share of all the echo (-33 dB): loudspeakers
/// distort, which spreads the loud bands' sound over the others.
const SPREAD: f32 = 5e-4;
/// Time constants, in seconds: of the filter's estimate and of the room that
/// rings on after it; of what the filter usually leaves, at first and later.
const SMOOTH_S: f32 = 0.06;
const USUAL_FIRST_S: f32 = 0.3;
const USUAL_S: f32 = 3.0;
/// More than this much louder (in power, 5 dB) than the echo may be, the
/// error is mostly near-end sound, which is learnt from a tenth as fast.
const NEAR: f32 = 3.0;
const NEAR_SLOWER: f32 = 0.1;
/// The least noise power over this many windows of this length (in seconds)
/// gives the noise, which is this much louder (5 dB).
const WINDOWS: usize = 3;
const WINDOW_S: f32 = 0.8;
const NOISE: f32 = 3.0;
/// A filter in its place removes as much sound as it expects of echo,
/// whoever talks. One that removes less than this share of it (over about
/// 60 ms) subtracts its echo where that no longer is, and may leave this
/// many times as much as is missing.
const HELPS: f32 = 0.3;
const MISPLACED: f32 = 2.0;
/// What the filter leaves is known once it has helped for `KNOWN_S` seconds of
/// audible echo. After a pause the echo may come with another delay (the sound
/// card may have been started again), so the filter has to show for `FITS_S`
/// that it is still in its place. Until then anything may be echo, unless so
/// much far-end sound had none that there is none.
const KNOWN_S: f32 = 0.5;
const FITS_S: f32 = 0.2;
const NONE_S: f32 = 2.0;
/// For so long after a pause it may leave more than usual (2 dB).
const SETTLED_S: f32 = 1.0;
const UNSETTLED: f32 = 1.6;

pub(super) struct Left {
    /// The bands' first bins, and the end of the last.
    edges: [usize; BANDS + 1],
    /// Per band: the echo the filter expects, held while the room rings; what
    /// the filter usually leaves, and of how much echo; the error's smoothed
    /// power and its least in this window and the ones before.
    held: [f32; BANDS],
    usual: [f32; BANDS],
    of: [f32; BANDS],
    smooth: [f32; BANDS],
    least: [[f32; BANDS]; WINDOWS],
    /// Blocks in this window.
    window: u32,
    /// Smoothed power of capture, error and echo estimate.
    d: f32,
    e: f32,
    y: f32,
    /// Blocks of audible echo that have been learnt from, and in how many of
    /// them the filter helped; blocks of far-end sound since the last pause.
    learnt: u32,
    helped: u32,
    since: u32,
    /// In how many more blocks the filter fitted than not since the last
    /// pause, until it has shown that it is in its place; and blocks of
    /// far-end sound since what it leaves was last known.
    fits: u32,
    placed: bool,
    unknown: u32,
    /// The power of the echo that may be left (and of the noise) as a share
    /// of the error's.
    share: f32,
    // Per-block coefficients.
    c_smooth: f32,
    ring: f32,
    window_blocks: u32,
    per_second: f32,
}

impl Left {
    pub(super) fn new(rate: u32, block: usize) -> Left {
        let bin_hz = rate as f32 / (2 * block) as f32;
        let highest = HIGHEST_HZ.min(0.45 * rate as f32);
        // Even steps to 1 kHz, as the ear's bands are, then even ratios.
        let mut edges = [0; BANDS + 1];
        for (i, e) in edges.iter_mut().enumerate() {
            let low = BANDS / 2;
            let hz = if i <= low {
                LOWEST_HZ + (1_000.0 - LOWEST_HZ) * i as f32 / low as f32
            } else {
                1_000.0 * num_traits::Float::powf(highest / 1_000.0, (i - low) as f32 / (BANDS - low) as f32)
            };
            *e = (hz / bin_hz) as usize;
        }
        for i in 1..=BANDS {
            edges[i] = edges[i].max(edges[i - 1] + 1).min(block + 1);
        }
        let mut left = Left {
            edges,
            held: [0.0; BANDS],
            usual: [0.0; BANDS],
            of: [0.0; BANDS],
            smooth: [0.0; BANDS],
            least: [[0.0; BANDS]; WINDOWS],
            window: 0,
            d: 0.0,
            e: 0.0,
            y: 0.0,
            learnt: 0,
            helped: 0,
            since: 0,
            fits: 0,
            placed: false,
            unknown: 0,
            share: 0.0,
            c_smooth: smoothing(block, rate, SMOOTH_S),
            ring: 1.0 - smoothing(block, rate, SMOOTH_S),
            window_blocks: (WINDOW_S * rate as f32 / block as f32) as u32,
            per_second: rate as f32 / block as f32,
        };
        left.reset();
        left
    }

    pub(super) fn reset(&mut self) {
        self.least = [[f32::MAX; BANDS]; WINDOWS];
        self.smooth = [0.0; BANDS];
        self.window = 0;
        self.forget();
    }

    /// Forgets what the filter usually leaves (it was cleared, and the echo
    /// is somewhere else).
    pub(super) fn forget(&mut self) {
        self.held = [0.0; BANDS];
        self.usual = [0.0; BANDS];
        self.of = [0.0; BANDS];
        self.d = 0.0;
        self.e = 0.0;
        self.y = 0.0;
        self.learnt = 0;
        self.helped = 0;
        self.share = 0.0;
        self.unknown = 0;
        self.pause();
    }

    /// There is no echo: the filter was cleared of what else it had learnt.
    pub(super) fn none(&mut self) {
        let unknown = self.unknown;
        self.forget();
        self.unknown = unknown;
    }

    /// Nothing has played for a while.
    pub(super) fn pause(&mut self) {
        self.since = 0;
        self.fits = 0;
        self.placed = false;
    }

    /// The echo is loud enough to judge the filter by it.
    pub(super) fn audible(&self) -> bool {
        self.y > 10.0 * self.noise()
    }

    /// How much sound the filter removes of what it expects of echo, over
    /// about 60 ms: about 1 where it is right (whoever talks), 0 or less
    /// where the echo no longer is where the filter has it.
    pub(super) fn helps(&self) -> f32 {
        (self.d - self.e) / (self.y + TINY)
    }

    /// The power of the echo that may be left, and of the noise, as a share
    /// of the error's power.
    pub(super) fn share(&self) -> f32 {
        self.share
    }

    /// The power of the noise in a block, in the bands of the comparison.
    pub(super) fn noise(&self) -> f32 {
        (0..BANDS).map(|i| self.band_noise(i)).sum()
    }

    fn band_noise(&self, i: usize) -> f32 {
        let least = self.least.iter().map(|w| w[i]).fold(f32::MAX, f32::min);
        if least < f32::MAX { least } else { 0.0 }
    }

    /// Follows a block's powers: capture, error and echo estimate per bin.
    /// `far`: the far end plays.
    pub(super) fn update(&mut self, pd: &[f32], pe: &[f32], py: &[f32], far: bool) {
        let band = |v: &[f32], i: usize| v[self.edges[i]..self.edges[i + 1]].iter().sum::<f32>();
        let (mut d, mut e, mut y) = ([0.0f32; BANDS], [0.0f32; BANDS], [0.0f32; BANDS]);
        for i in 0..BANDS {
            (d[i], e[i], y[i]) = (band(pd, i), band(pe, i), band(py, i));
        }
        let (sum_d, sum_e, sum_y): (f32, f32, f32) = (d.iter().sum(), e.iter().sum(), y.iter().sum());
        // Digital silence (a microphone that has not started) is no noise.
        if sum_d > 0.0 {
            self.follow_noise(&e);
        }
        let c = self.c_smooth;
        self.d += c * (sum_d - self.d);
        self.e += c * (sum_e - self.e);
        self.y += c * (sum_y - self.y);
        for (h, &y) in self.held.iter_mut().zip(&y) {
            *h = y.max(*h * self.ring);
        }
        if !far {
            self.share = 0.0;
            return;
        }
        self.since = self.since.saturating_add(1);
        // The usual share of the echo in each band, and the noise.
        let all: f32 = self.held.iter().sum();
        let echo: [f32; BANDS] = core::array::from_fn(|i| self.held[i] + SPREAD * all);
        let mut may = NOISE * self.noise();
        for ((&echo, &usual), &of) in echo.iter().zip(&self.usual).zip(&self.of) {
            may += if of > 0.0 { usual / of * echo } else { echo };
        }
        let audible = self.audible();
        if audible {
            may = may.max(MISPLACED * (HELPS - self.helps()).max(0.0) * all);
        }
        if !self.follow_place(audible) {
            may = may.max(sum_d).max(sum_e);
        }
        if !self.lasts(self.since, SETTLED_S) {
            may *= UNSETTLED;
        }
        self.share = (may + TINY) / (sum_e + TINY);
        // Learn from it, more slowly while someone talks.
        if audible {
            self.learnt = self.learnt.saturating_add(1);
            self.helped = self.helped.saturating_add(u32::from(self.helps() > HELPS));
            let seconds = (0.5 * self.learnt as f32 / self.per_second).clamp(USUAL_FIRST_S, USUAL_S);
            let mut c = 1.0 / (seconds * self.per_second);
            if self.share * NEAR < 1.0 {
                c *= NEAR_SLOWER;
            }
            for i in 0..BANDS {
                let left = (e[i] - 0.5 * NOISE * self.band_noise(i)).max(0.0);
                self.usual[i] += c * (left - self.usual[i]);
                self.of[i] += c * (echo[i] - self.of[i]);
            }
        }
    }

    fn lasts(&self, blocks: u32, seconds: f32) -> bool {
        blocks as f32 >= seconds * self.per_second
    }

    /// Follows whether the filter is in its place. True once what it leaves is
    /// known, or that there is no echo.
    fn follow_place(&mut self, audible: bool) -> bool {
        if audible {
            let fits = self.helps() > HELPS;
            self.fits = if fits { self.fits.saturating_add(1) } else { self.fits.saturating_sub(1) };
        }
        self.placed |= self.lasts(self.fits, FITS_S);
        if self.placed && self.lasts(self.helped, KNOWN_S) {
            self.unknown = 0;
            return true;
        }
        self.unknown = self.unknown.saturating_add(1);
        self.lasts(self.unknown, NONE_S)
    }

    /// The noise in each band: the least of the error's smoothed power over
    /// the last few windows, so that a moment of silence (a microphone that
    /// is just starting) is soon forgotten.
    fn follow_noise(&mut self, e: &[f32; BANDS]) {
        if self.window >= self.window_blocks {
            self.window = 0;
            self.least.rotate_right(1);
            self.least[0] = self.smooth;
        }
        self.window += 1;
        for ((s, least), &e) in self.smooth.iter_mut().zip(&mut self.least[0]).zip(e) {
            *s = if *s > 0.0 { *s + self.c_smooth * (e - *s) } else { e };
            *least = least.min(*s);
        }
    }
}
