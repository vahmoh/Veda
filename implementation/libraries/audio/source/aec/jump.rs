// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Finding an echo that jumped: a sound card that loses or repeats a piece
//! of sound moves the echo by as much, in the middle of a word (see the
//! module documentation of [`super`]).

use alloc::vec;
use alloc::vec::Vec;

use super::EchoCanceller;
use super::filter::Partitions;
use crate::fft::RealFft;

/// The capture that is compared (128 ms), and how far the echo is looked for
/// on either side of where it was (48 ms: a few of a sound card's periods),
/// in blocks.
const WINDOW: usize = 16;
const REACH: usize = 6;
/// Blocks of echo estimate that this takes, and the FFT that correlates them
/// with the capture (without wrapping round), in blocks.
const SPAN: usize = WINDOW + 2 * REACH;
const FFT: usize = 32;
/// The reference's history reaches this many blocks further back than the
/// filters'.
pub(super) const HISTORY: usize = WINDOW + REACH;
/// The filter is right while it removes this share of the echo it expects
/// and leaves less than this share (-7 dB) of the capture's window. It is
/// kept once it has been right for this long (seconds of audible echo): one
/// that has just begun to learn a moved echo knows only the last sounds.
const HELPS: f32 = 0.8;
const EXPLAINS: f32 = 0.2;
const SURE_S: f32 = 0.5;
/// The echo is somewhere else when the kept filter leaves less than half as
/// much of the window there as either filter does now, or none would; or no
/// more than they do, in this many searches in a row that find it at the
/// same place (give or take two samples).
const BETTER: f32 = 0.5;
const AGREE: u32 = 4;
const SAME: usize = 2;
/// Blocks between two searches (the window fills with the moved echo), and
/// searches before the filters are left to learn the echo anew.
const PAUSE: u32 = 4;
const SEARCHES: u32 = 12;

/// What the search keeps from block to block.
pub(super) struct Jump {
    fft: RealFft,
    /// The last [`WINDOW`] blocks of the capture; and the energy in each of
    /// them (a ring) of the capture and of the two filters' errors.
    cap: Vec<f32>,
    energy: [[f32; 3]; WINDOW],
    at: usize,
    /// The main filter when it last was sure to be right, and its bulk
    /// delay; for how many blocks in a row it has been right now, and how
    /// many it takes to be sure.
    known: Partitions,
    known_delay: usize,
    right: u32,
    sure: u32,
    /// Scratch: the echo estimate (or an impulse response), the correlation,
    /// and two spectra.
    est: Vec<f32>,
    pad: Vec<f32>,
    a_re: Vec<f32>,
    a_im: Vec<f32>,
    b_re: Vec<f32>,
    b_im: Vec<f32>,
    /// Searches left since the filter last was right, and blocks before the
    /// next one.
    left: u32,
    wait: u32,
    /// Where the last searches found the echo, and how many of them.
    place: isize,
    agree: u32,
}

impl Jump {
    pub(super) fn new(rate: u32, block: usize, parts: usize) -> Jump {
        let n = FFT * block;
        let spec = || vec![0.0f32; n / 2 + 1];
        Jump {
            fft: RealFft::new(n),
            cap: vec![0.0; WINDOW * block],
            energy: [[0.0; 3]; WINDOW],
            at: 0,
            known: Partitions::new(parts, block + 1),
            known_delay: 0,
            right: 0,
            sure: (SURE_S * rate as f32 / block as f32) as u32,
            est: vec![0.0; n.max(parts * block)],
            pad: vec![0.0; n],
            a_re: spec(),
            a_im: spec(),
            b_re: spec(),
            b_im: spec(),
            left: 0,
            wait: 0,
            place: 0,
            agree: 0,
        }
    }

    /// The energy of the main filter's and of the shadow's error over the last
    /// [`WINDOW`] blocks.
    pub(super) fn errors(&self) -> (f32, f32) {
        self.energy.iter().fold((0.0, 0.0), |(main, shadow), e| (main + e[1], shadow + e[2]))
    }

    pub(super) fn reset(&mut self) {
        self.cap.fill(0.0);
        self.energy = [[0.0; 3]; WINDOW];
        self.known.clear();
        self.right = 0;
        self.left = 0;
        self.wait = 0;
        self.agree = 0;
    }

    /// Adds a block of the capture.
    pub(super) fn push(&mut self, cap: &[f32]) {
        let b = cap.len();
        let keep = self.cap.len() - b;
        self.cap.copy_within(b.., 0);
        self.cap[keep..].copy_from_slice(cap);
    }

    /// Where the capture's window fits the echo estimate `est` (that starts
    /// `REACH` blocks before it) best: how many samples later than the
    /// filter has it, and the energy that this leaves of the window.
    fn find(&mut self, block: usize) -> (isize, f32) {
        let (w, reach) = (WINDOW * block, REACH * block);
        self.pad[..w].copy_from_slice(&self.cap);
        self.pad[w..].fill(0.0);
        self.fft.forward(&self.est[..FFT * block], &mut self.a_re, &mut self.a_im);
        self.fft.forward(&self.pad, &mut self.b_re, &mut self.b_im);
        for k in 0..self.a_re.len() {
            let (ar, ai, br, bi) = (self.a_re[k], self.a_im[k], self.b_re[k], self.b_im[k]);
            self.a_re[k] = ar * br + ai * bi;
            self.a_im[k] = ai * br - ar * bi;
        }
        self.fft.inverse(&self.a_re, &self.a_im, &mut self.pad);
        let cap = energy(&self.cap);
        let mut est = energy(&self.est[..w]);
        let (mut least, mut at) = (f32::MAX, reach);
        for i in 0..=2 * reach {
            let left = cap + est - 2.0 * self.pad[i];
            if left < least {
                (least, at) = (left, i);
            }
            if i < 2 * reach {
                est += self.est[i + w] * self.est[i + w] - self.est[i] * self.est[i];
            }
        }
        // (Found further on in the estimate, the echo comes earlier.)
        (reach as isize - at as isize, least)
    }
}

fn energy(v: &[f32]) -> f32 {
    v.iter().map(|v| v * v).sum()
}

impl EchoCanceller {
    /// Keeps the main filter while it is right; when neither filter explains
    /// the capture any more, looks for the echo a little earlier or later
    /// than the kept one has it. The shadow takes that filter, moved to
    /// there, and the main filter takes the shadow's as soon as it proves
    /// better (see `compare_filters`).
    pub(super) fn follow_jump(&mut self) {
        let j = &mut self.jump;
        j.energy[j.at] = [energy(&self.cap_in), energy(&self.err), energy(&self.sh_err)];
        j.at = (j.at + 1) % WINDOW;
        j.wait = j.wait.saturating_sub(1);
        if !self.left.audible() {
            return;
        }
        let sum = |i: usize| j.energy.iter().map(|e| e[i]).sum::<f32>();
        let (cap, main, shadow) = (sum(0), sum(1), sum(2));
        if main < EXPLAINS * cap && self.left.helps() > HELPS {
            j.right = j.right.saturating_add(1);
            j.left = SEARCHES;
        } else {
            j.right = 0;
        }
        if j.wait > 0 {
            return;
        }
        if j.right >= j.sure {
            j.known.copy_from(&self.w);
            j.known_delay = self.delay;
            j.wait = PAUSE;
            j.agree = 0;
            return;
        }
        // (Nothing to look for before a filter was kept, or in the noise: in a
        // pause, a search finds what the last one did, which proves nothing.)
        let last = |i: usize| j.energy[(j.at + WINDOW - 1 - i) % WINDOW][0];
        let new = (0..PAUSE as usize).map(last).sum::<f32>();
        let loud = 4.0 * self.left.noise() / self.block as f32;
        if j.left == 0 || j.known.scanned == 0 || cap < WINDOW as f32 * loud || new < PAUSE as f32 * loud {
            return;
        }
        j.left -= 1;
        j.wait = PAUSE;
        self.expect_around();
        let (later, left) = self.jump.find(self.block);
        let now = main.min(shadow).min(cap);
        let j = &mut self.jump;
        j.agree = if left > now {
            0
        } else if later.abs_diff(j.place) <= SAME {
            j.agree + 1
        } else {
            1
        };
        j.place = later;
        if left < BETTER * now || j.agree >= AGREE {
            j.agree = 0;
            // (Until the window holds only what came after.)
            j.wait = WINDOW as u32;
            self.probe_wait = self.probe_wait.max(WINDOW as u32);
            self.move_shadow(later);
        }
    }

    /// The kept filter's echo estimate for the capture's window and `REACH`
    /// blocks on either side of it, clipped as the microphone would. (What it
    /// would need of sound that has not been played yet counts as silence.)
    fn expect_around(&mut self) {
        let (b, nk, np) = (self.block, self.bins, self.parts);
        for i in 0..SPAN {
            // This block comes `ahead` blocks after the newest.
            let ahead = (i + 1) as isize - (WINDOW + REACH) as isize;
            self.s1_re.fill(0.0);
            self.s1_im.fill(0.0);
            for p in 0..np {
                let Ok(age) = usize::try_from((self.jump.known_delay + p) as isize - ahead) else { continue };
                let s = self.slot_at(age, 0);
                if !self.x_silent[s] {
                    let (x_re, x_im) = (&self.x_re[s * nk..(s + 1) * nk], &self.x_im[s * nk..(s + 1) * nk]);
                    self.jump.known.add_estimate(p, x_re, x_im, &mut self.s1_re, &mut self.s1_im);
                }
            }
            self.fft.inverse(&self.s1_re, &self.s1_im, &mut self.time);
            for (o, &v) in self.jump.est[i * b..(i + 1) * b].iter_mut().zip(&self.time[b..]) {
                *o = v.clamp(-1.0, 1.0);
            }
        }
        self.jump.est[SPAN * b..].fill(0.0);
    }

    /// The shadow takes the kept filter's coefficients, for an echo that
    /// comes `later` samples later (or earlier): whole blocks move its bulk
    /// delay, the rest its impulse response.
    fn move_shadow(&mut self, later: isize) {
        let b = self.block as isize;
        let j = &mut self.jump;
        let blocks = (later + b / 2).div_euclid(b);
        let delay = (j.known_delay as isize + blocks).clamp(0, self.max_delay as isize);
        let rest = later - (delay - j.known_delay as isize) * b;
        self.sh.copy_moved(&j.known, rest, &mut self.fft, &mut self.time, &mut j.est);
        self.sh_delay = delay as usize;
        self.sh_jumped = true;
        self.trial = 0;
        // The two filters are compared from here on.
        self.cmp_d = 0.0;
        self.cmp_s = 0.0;
        self.davg1 = 0.0;
        self.davg2 = 0.0;
        self.dvar1 = 0.0;
        self.dvar2 = 0.0;
    }
}
