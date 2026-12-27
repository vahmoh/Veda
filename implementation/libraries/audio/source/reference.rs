// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the loudspeakers play, handed to an echo canceller in step with
//! what the microphone records.
//!
//! The canceller compares the two sample by sample: it learns how the sound
//! that was played comes back. A reference that skips or repeats a few
//! milliseconds makes another echo of it each time, which nobody can learn.
//! And the devices' clocks cannot place every piece anew: sound cards take
//! and hand over their sound in bursts, and a driver has to wait its turn, so
//! that each piece seems to be another 10 or 20 ms late.
//!
//! So [`Reference`] hands out what was played *in one piece*, the next
//! sample after the last, as the microphone's sound is one piece. The clocks
//! only watch over it: the reference is to be a little ahead of the
//! microphone, since an echo cannot be learnt from sound that comes after
//! it. It is put there once the clocks are sure, half a second after the
//! output started (which plays silence until then, if it can), and moved
//! when it is not there any more. That takes a card that lost or repeated
//! sound more than once: the canceller follows a small jump by itself, and
//! moving the reference is one more, which it is told of.
//!
//! A computer that was held up may have less left to play than the reference
//! is to be ahead. What the microphone recorded then waits for a moment
//! ([`Reference::ready`]): silence instead of the sound that is still to be
//! written would put all that follows out of step.

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use crate::mix;
use crate::resample::Resampler;

/// The rate of the reference.
pub const RATE: u32 = 16_000;
/// Reference kept, in samples (two seconds).
const KEEP: usize = 2 * RATE as usize;
/// Frames taken at once.
const BLOCK: usize = 4096;

/// How far the reference is ahead of what is heard while the microphone
/// records (in samples): where it is put, and the least and the most that it
/// may be later (25, 10 and 60 ms).
const LEAD: i64 = 400;
const LEAST_LEAD: i64 = 160;
const MOST_LEAD: i64 = 960;
/// The device's clock is sure this long after it started.
const SURE_NS: u64 = 500_000_000;
/// It is moved once it has been out of these for this long: a clock can be
/// wrong for a moment, when the whole computer was held up.
const ASTRAY_NS: u64 = 100_000_000;

/// A [`Clock`] goes by the last half a second, in slices of a tenth: longer
/// than any sound card's burst.
const SLICES: u64 = 5;
const SLICE_NS: u64 = 100_000_000;

/// When a device got to its frames, from the moments at which its driver
/// noticed. Those are late, by more or less, and never early: the least late
/// one of the last half a second is right.
#[derive(Debug, Clone)]
pub struct Clock {
    rate: u32,
    /// Of the last slices of time that had a stamp: which slice, and the
    /// earliest that frame 0 can have been by its stamps.
    slices: [Option<(u64, i64)>; SLICES as usize],
    /// The last stamp's slice.
    last: u64,
}

impl Clock {
    /// The clock of a device at `rate` frames a second.
    pub fn new(rate: u32) -> Clock {
        Clock { rate: rate.max(1), slices: [None; SLICES as usize], last: 0 }
    }

    /// The driver noticed at `ns` that the device had got to frame `frame`,
    /// or says so: whatever it says, the clock is only as wrong as that.
    pub fn stamp(&mut self, frame: u64, ns: u64) {
        let start = signed(ns as u128).saturating_sub(self.length(frame));
        self.last = ns / SLICE_NS;
        match &mut self.slices[(self.last % SLICES) as usize] {
            Some((slice, earliest)) if *slice == self.last => *earliest = start.min(*earliest),
            other => *other = Some((self.last, start)),
        }
    }

    /// When the device got to frame `frame`, or will; `None` before the first
    /// stamp.
    pub fn when(&self, frame: u64) -> Option<u64> {
        Some(self.start()?.saturating_add(self.length(frame)).max(0) as u64)
    }

    /// The frame that the device gets to at `ns`; `None` before the first
    /// stamp.
    pub fn frame_at(&self, ns: u64) -> Option<u64> {
        let since = signed(ns as u128).saturating_sub(self.start()?).max(0);
        Some((since as u128 * self.rate as u128 / 1_000_000_000) as u64)
    }

    /// When the device would have been at frame 0, had it always run as it
    /// does now.
    fn start(&self) -> Option<i64> {
        let recent = self.slices.iter().flatten().filter(|(slice, _)| slice.saturating_add(SLICES) > self.last);
        recent.map(|&(_, start)| start).min()
    }

    /// How long `frames` last.
    fn length(&self, frames: u64) -> i64 {
        signed(frames as u128 * 1_000_000_000 / self.rate as u128)
    }
}

fn signed(ns: u128) -> i64 {
    ns.min(i64::MAX as u128) as i64
}

/// The sound written to an output device, as 16 kHz mono (see the module
/// documentation).
pub struct Reference {
    resampler: Resampler,
    mono: Vec<i16>,
    pulled: Vec<i16>,
    /// The last two seconds of it, and which sample is the first of them.
    kept: VecDeque<i16>,
    start: u64,
    /// The sample to hand out next.
    next: u64,
    /// The device's rate, its frame that sample 0 was, and the next one to be
    /// written.
    rate: u32,
    origin: u64,
    written: u64,
    /// The device's clock, and since when it goes; and the frame at which the
    /// device ran out of sound.
    clock: Clock,
    clocked: Option<u64>,
    ran_out: Option<u64>,
    /// The reference was put in step since the output started; and since when
    /// it has not been in step.
    placed: bool,
    astray: Option<u64>,
    /// The output started, or the reference was moved, since the last read.
    moved: bool,
}

impl Reference {
    /// The reference for a device at `rate` that has had `origin` frames so
    /// far.
    pub fn new(rate: u32, origin: u64) -> Reference {
        Reference {
            resampler: Resampler::new(rate, RATE, 1),
            mono: vec![0; BLOCK],
            pulled: vec![0; BLOCK],
            kept: VecDeque::with_capacity(KEEP + BLOCK),
            start: 0,
            next: 0,
            rate: rate.max(1),
            origin,
            written: origin,
            clock: Clock::new(rate),
            clocked: None,
            ran_out: None,
            placed: false,
            astray: None,
            moved: true,
        }
    }

    /// Adds frames written to the device (`channels` interleaved).
    pub fn push(&mut self, frames: &[i16], channels: usize) {
        for chunk in frames.chunks(BLOCK * channels) {
            let n = chunk.len() / channels;
            self.written = self.written.saturating_add(n as u64);
            if channels == 1 {
                self.mono[..n].copy_from_slice(chunk);
            } else {
                mix::convert_channels(chunk, channels, &mut self.mono[..n], 1);
            }
            self.resampler.push(&self.mono[..n]);
            loop {
                let got = self.resampler.pull(&mut self.pulled);
                if got == 0 {
                    break;
                }
                self.kept.extend(&self.pulled[..got]);
            }
        }
        let excess = self.kept.len().saturating_sub(KEEP);
        self.kept.drain(..excess);
        self.start += excess as u64;
        self.next = self.next.max(self.start);
    }

    /// The driver noticed at `ns` that the device had played up to frame
    /// `frame`. (Once it has run out of sound, it stands still: its clock
    /// starts anew when it goes on.)
    pub fn played(&mut self, frame: u64, ns: u64) {
        if self.ran_out.is_some_and(|out| out != frame) {
            self.interrupted();
            self.placed = false;
        }
        self.clock.stamp(frame, ns);
        self.ran_out = (frame >= self.written).then_some(frame);
    }

    /// The frame that the device plays at `ns`, as far as it has one; `None`
    /// before it has played any.
    pub fn playing(&self, ns: u64) -> Option<u64> {
        self.clock.frame_at(ns)
    }

    /// The device was not given more in time, and played silence of its own:
    /// what it plays from now on is heard later than its clock says.
    pub fn interrupted(&mut self) {
        self.clock = Clock::new(self.rate);
        self.clocked = None;
        self.astray = None;
        self.moved = true;
    }

    /// How many of the microphone's next `wanted` samples, the last of which
    /// was recorded at `ns`, can have their reference: all, unless it is still
    /// to be written. That is waited for while the device had something to
    /// play at `ns`; when it had not, there was silence.
    pub fn ready(&self, ns: u64, wanted: usize) -> usize {
        let plays = self.ran_out.is_none() && self.playing(ns).is_some_and(|frame| frame < self.written);
        let written = (self.start + self.kept.len() as u64 - self.next) as usize;
        if plays { wanted.min(written) } else { wanted }
    }

    /// Fills `out` with the reference for the microphone's next samples, the
    /// first of which was recorded at `ns`: what follows the last ones, and
    /// silence for what has not been written yet. `true` if its echo may come
    /// sooner or later from now on.
    pub fn read(&mut self, ns: u64, out: &mut [i16]) -> bool {
        self.keep_in_step(ns);
        let at = (self.next - self.start) as usize;
        let n = out.len().min(self.kept.len() - at);
        for (o, &s) in out.iter_mut().zip(self.kept.range(at..at + n)) {
            *o = s;
        }
        out[n..].fill(0);
        self.next += n as u64;
        core::mem::take(&mut self.moved)
    }

    /// Puts the reference in step with what the device played at `ns` once the
    /// clocks are sure of that, and again when it has been too far ahead, or
    /// not far enough, for a while. (With all of the sound handed out, there
    /// is nothing to move.)
    fn keep_in_step(&mut self, ns: u64) {
        let end = self.start + self.kept.len() as u64;
        let Some(frame) = self.playing(ns).filter(|_| self.next < end) else {
            self.astray = None;
            return;
        };
        let playing = frame.saturating_sub(self.origin) as u128 * RATE as u128 / self.rate as u128;
        let playing = playing.min(end as u128) as i64;
        let clocked = ns.saturating_sub(*self.clocked.get_or_insert(ns));
        if self.placed && (LEAST_LEAD..=MOST_LEAD).contains(&(self.next as i64 - playing)) {
            self.astray = None;
            return;
        }
        let astray = ns.saturating_sub(*self.astray.get_or_insert(ns));
        if clocked < SURE_NS || astray < ASTRAY_NS {
            return;
        }
        self.next = ((playing + LEAD) as u64).clamp(self.start, end);
        self.placed = true;
        self.astray = None;
        self.moved = true;
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/audio/reference/tests.rs"]
mod tests;
