// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How loud the echo may be that the main filter leaves in its error: what a
//! voice assistant needs to tell the user's voice from its own (see the
//! module documentation of [`super`]).
//!
//! It may be the share of what the far end plays that the filter usually
//! leaves, and part of what the filter expects of echo now (a larger part
//! until new sounds have tried it); all of that and more while the filter is
//! not known to be right. It is never more than the microphone has shown that
//! an echo can be ([`super::most`]).

use super::most::Most;
use super::{FAR_FLOOR, TINY, smoothing};

/// Bands of the comparison, from 125 Hz to 6 kHz.
pub(super) const BANDS: usize = 20;
const LOWEST_HZ: f32 = 125.0;
const HIGHEST_HZ: f32 = 6_250.0;
/// Each band may also hold this share of all the echo (-33 dB): loudspeakers
/// distort, which spreads the loud bands' sound over the others.
const SPREAD: f32 = 5e-4;
/// Time constants, in seconds: of the powers that are compared; of what the
/// filter usually leaves, at first and later.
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
/// Zeros for so long (in seconds) are what a headset gives while nobody
/// speaks; fewer are a piece of sound that was lost.
const SILENT_S: f32 = 0.2;
/// A filter in its place removes as much sound as it expects of echo,
/// whoever talks. One that removes less than this share of it (over about
/// 60 ms) subtracts its echo where that no longer is, and may leave this
/// many times as much as is missing.
const HELPS: f32 = 0.3;
const MISPLACED: f32 = 2.0;
/// What the filter leaves is known once it has helped for `KNOWN_S` seconds of
/// audible echo, and not until `DOUBT_S` after the last doubt about where the
/// echo is. While it is not known, anything may be echo.
const KNOWN_S: f32 = 0.5;
const DOUBT_S: f32 = 0.5;
/// It takes `FITS_S` more of fitting than not to show that the filter is in its
/// place, and as much of the opposite to show that it has to learn the echo
/// anew.
const FITS_S: f32 = 0.15;
/// Up to all of the echo may be left at first, half as much after every
/// `TRUST_S` that the filter helped, and never less than `LEAST` (-16 dB) of
/// what it was within about `HOLD_S`: a sound that did not play before (an
/// instrument, the hiss at the end of a word) is learnt anew where it lies.
const TRUST_S: f32 = 0.33;
const LEAST: f32 = 2.5e-2;
const HOLD_S: f32 = 0.2;
/// Only new sounds try a filter: one that has learnt a chord while it was held
/// removes it, however wrong it is, and fails at the next note. Up to
/// `UNTRIED` times `LEAST` (-10 dB) may be left before it has been tried, and
/// what that is too much halves with every `TRIED_S` of new sound that the
/// filter helped with.
const UNTRIED: f32 = 4.0;
const TRIED_S: f32 = 0.05;
/// After this much of it a filter knows better than the onsets where the echo
/// is: someone who talks may have onsets like those of what plays.
const PROVEN_S: f32 = 0.2;

pub(super) struct Left {
    /// The bands' first bins, and the end of the last.
    edges: [usize; BANDS + 1],
    /// Per band: what the filter usually leaves, and of how much of the far
    /// end's power; the error's smoothed power and its least in this window
    /// and the ones before.
    usual: [f32; BANDS],
    of: [f32; BANDS],
    smooth: [f32; BANDS],
    least: [[f32; BANDS]; WINDOWS],
    /// The microphone has given more than zeros: one that has not may not have
    /// started.
    started: bool,
    /// Blocks in this window.
    window: u32,
    /// Smoothed power of capture, error and echo estimate, and the last held
    /// while the room rings.
    d: f32,
    e: f32,
    y: f32,
    echo: f32,
    /// Blocks of audible echo that have been learnt from, and in how many of
    /// them the filter helped.
    learnt: u32,
    helped: u32,
    /// How much new sound it helped with, in blocks.
    tried: f32,
    /// The filter is taken to be in its place; and in how many more blocks it
    /// fitted than not, up to as many as show that (or, below zero, that it is
    /// not).
    placed: bool,
    fits: i32,
    /// Blocks for which the echo may still come as it did before it moved.
    before: u32,
    /// Blocks for which it is still in doubt whose echo the filter removes.
    doubt: u32,
    /// How loud the whole echo can be.
    most: Most,
    /// The power of the echo that may be left (and of the noise) as a share
    /// of the error's.
    share: f32,
    // Per-block coefficients.
    c_smooth: f32,
    hold: f32,
    window_blocks: u32,
    per_second: f32,
}

impl Left {
    /// `span`: how many blocks after the far end's sound its echo may come.
    pub(super) fn new(rate: u32, block: usize, span: usize) -> Left {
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
            usual: [0.0; BANDS],
            of: [0.0; BANDS],
            smooth: [0.0; BANDS],
            least: [[0.0; BANDS]; WINDOWS],
            started: false,
            window: 0,
            d: 0.0,
            e: 0.0,
            y: 0.0,
            echo: 0.0,
            learnt: 0,
            helped: 0,
            tried: 0.0,
            placed: false,
            fits: 0,
            before: 0,
            doubt: 0,
            // (Bins 0..=B of a 2B window hold about half of 2B x energy.)
            most: Most::new(rate, block, span, FAR_FLOOR * (2 * block * block) as f32),
            share: 0.0,
            c_smooth: smoothing(block, rate, SMOOTH_S),
            hold: 1.0 - smoothing(block, rate, HOLD_S),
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
        self.stopped();
        self.most.reset();
        self.forget();
    }

    /// The filter was cleared, or is another one now.
    pub(super) fn forget(&mut self) {
        self.d = 0.0;
        self.e = 0.0;
        self.y = 0.0;
        self.echo = 0.0;
        self.share = 0.0;
        self.learn_anew();
    }

    /// Forgets what the filter usually leaves.
    fn learn_anew(&mut self) {
        self.usual = [0.0; BANDS];
        self.of = [0.0; BANDS];
        self.learnt = 0;
        self.moved(0);
    }

    /// Nothing has played for so long that no echo is left.
    pub(super) fn rest(&mut self) {
        self.most.rest();
    }

    /// The microphone stops: zeros that it gives from now on tell nothing.
    pub(super) fn stopped(&mut self) {
        self.started = false;
    }

    /// The echo may come with another delay from now on: the filter has to
    /// show that it knows it. What was on its way still comes as before, which
    /// shows nothing: a sound is heard for `lasts` blocks after it played.
    pub(super) fn moved(&mut self, lasts: usize) {
        self.before = lasts.saturating_sub(self.most.quiet()) as u32;
        self.helped = 0;
        self.tried = 0.0;
        self.placed = false;
        self.fits = 0;
    }

    /// The echo is to be looked for: the filter has not learnt it, or lately
    /// it was as often wrong as right. (Someone who talks does not make it so:
    /// they hide the echo, but the filter goes on taking that much out of what
    /// they say.)
    pub(super) fn lost(&self) -> bool {
        self.fits <= 0 || !self.learnt()
    }

    /// The filter is trusted, and new sounds have shown it to be right.
    pub(super) fn proven(&self) -> bool {
        !self.lost() && self.tried >= PROVEN_S * self.per_second
    }

    /// The next block: whether the echo may as well come at another delay than
    /// the filter has. (That is no reason to look for it there while the
    /// filter removes it: someone may talk along with what plays.)
    pub(super) fn doubt(&mut self, doubt: bool) {
        self.doubt = if doubt { (DOUBT_S * self.per_second) as u32 } else { self.doubt.saturating_sub(1) };
    }

    /// The filter has helped for long enough.
    fn learnt(&self) -> bool {
        self.helped as f32 >= KNOWN_S * self.per_second
    }

    /// What the filter leaves is known.
    fn known(&self) -> bool {
        self.learnt() && self.doubt == 0
    }

    /// The microphone hears more than the room's noise.
    pub(super) fn heard(&self) -> bool {
        self.d > 2.0 * self.noise()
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

    /// The filter has made what is heard louder, over about 60 ms.
    pub(super) fn adds(&self) -> bool {
        self.e > self.d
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

    /// Follows a block's powers per bin: capture, error, echo estimate, and the
    /// far end's, both the latest and where its echo comes from (`None` while
    /// the filter has none to work on). `new`: the share of new sound there.
    /// `zeros`: for how many blocks the microphone has given nothing else.
    pub(super) fn update(
        &mut self,
        [pd, pe, py]: [&[f32]; 3],
        latest: &[f32],
        px: Option<&[f32]>,
        new: f32,
        zeros: f32,
    ) {
        let bands =
            |v: &[f32]| -> [f32; BANDS] { core::array::from_fn(|i| v[self.edges[i]..self.edges[i + 1]].iter().sum()) };
        let (d, e, y, x) = (bands(pd), bands(pe), bands(py), px.map_or([0.0; BANDS], bands));
        self.started |= zeros < 1.0;
        self.before = self.before.saturating_sub(1);
        self.most.update(&bands(latest), self.started.then_some(&d));
        let [sum_d, sum_e, sum_y] = [d, e, y].map(|v| v.iter().sum::<f32>());
        if self.started {
            self.follow_noise(&e, zeros);
        }
        let c = self.c_smooth;
        self.d += c * (sum_d - self.d);
        self.e += c * (sum_e - self.e);
        self.y += c * (sum_y - self.y);
        self.echo = sum_y.max(self.echo * self.hold);
        if px.is_none() && (self.known() || self.most.silent()) {
            self.share = 0.0;
            return;
        }
        // The far end in each band: its own sound there, and what the
        // loudspeaker spreads from the others; and the usual share of that.
        let all: f32 = x.iter().sum();
        let far = x.map(|x| x + SPREAD * all);
        let share = |i: usize| if self.of[i] > 0.0 { self.usual[i] / self.of[i] * far[i] } else { e[i] };
        let usual: f32 = (0..BANDS).map(share).sum();
        let (noise, most) = (NOISE * self.noise(), self.most.power());
        let audible = self.audible() && self.before == 0;
        // (Nothing is to be told where there is more than an echo could be.)
        if audible && self.d <= most + noise {
            self.follow_place(usual + noise);
        }
        let mut may = if self.known() {
            let halved = |blocks: f32, every: f32| num_traits::Float::exp2(-blocks / (every * self.per_second));
            let least = LEAST * (1.0 + (UNTRIED - 1.0) * halved(self.tried, TRIED_S));
            usual.max(least.max(halved(self.helped as f32, TRUST_S)) * self.echo)
        } else {
            f32::MAX
        };
        if audible {
            may = may.max(MISPLACED * (HELPS - self.helps()).max(0.0) * self.echo);
        }
        may = may.min(most).min(sum_d.max(sum_e)) + noise;
        self.share = (may + TINY) / (sum_e + TINY);
        // Learn from it, more slowly while someone talks.
        if audible {
            self.learnt = self.learnt.saturating_add(1);
            if self.helps() > HELPS {
                self.helped = self.helped.saturating_add(1);
                self.tried += new;
            }
            let seconds = (0.5 * self.learnt as f32 / self.per_second).clamp(USUAL_FIRST_S, USUAL_S);
            let mut c = 1.0 / (seconds * self.per_second);
            if self.share * NEAR < 1.0 {
                c *= NEAR_SLOWER;
            }
            for i in 0..BANDS {
                self.usual[i] += c * (e[i] - self.usual[i]);
                self.of[i] += c * (far[i] - self.of[i]);
            }
        }
    }

    /// Follows whether the filter is in its place, where it leaves `usual`.
    fn follow_place(&mut self, usual: f32) {
        let sure = (FITS_S * self.per_second) as i32;
        let fits = self.placed || self.e < 2.0 * usual;
        self.fits += if self.helps() > HELPS { i32::from(fits) } else { -1 };
        if self.fits >= sure {
            self.fits = sure;
            self.placed = true;
        } else if self.fits <= -sure {
            // The echo is somewhere else. The filter learns it anew.
            self.learn_anew();
        }
    }

    /// The noise in each band: the least of the error's smoothed power over
    /// the last few windows, so that a moment of silence (a microphone that
    /// is just starting) is soon forgotten.
    fn follow_noise(&mut self, e: &[f32; BANDS], zeros: f32) {
        if self.window >= self.window_blocks {
            self.window = 0;
            self.least.rotate_right(1);
            self.least[0] = self.smooth;
        }
        self.window += 1;
        if zeros >= SILENT_S * self.per_second {
            self.least[0] = [0.0; BANDS];
        }
        if zeros >= 1.0 {
            return;
        }
        for ((s, least), &e) in self.smooth.iter_mut().zip(&mut self.least[0]).zip(e) {
            *s = if *s > 0.0 { *s + self.c_smooth * (e - *s) } else { e };
            *least = least.min(*s);
        }
    }
}
