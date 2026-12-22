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
mod tests {
    use super::*;
    use alloc::format;

    const MS: u64 = 1_000_000;
    /// The sound cards' periods (10 ms), and how many of them the output keeps
    /// queued.
    const PERIOD: u64 = 160;
    const QUEUED: u64 = 8;
    /// When the bench starts (ms).
    const START: u64 = 5_000;

    /// A small deterministic random number generator.
    struct Rng(u64);

    impl Rng {
        fn up_to(&mut self, most: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % (most + 1)
        }
    }

    /// The sound that is played: a sample tells which one it is.
    fn sound(i: u64) -> i16 {
        (i % 30_000) as i16 + 1
    }

    /// A computer that plays and records at once, a millisecond at a time:
    /// the loudspeaker's card, the microphone's, and the reference between
    /// them. The cards take and hand over their sound in bursts, and the
    /// drivers notice up to 2 ms late.
    struct Bench {
        now: u64,
        rng: Rng,
        reference: Reference,
        /// Samples written, and played; and when the card last started (ms),
        /// at which sample, unless it stands still.
        written: u64,
        played: u64,
        started: Option<(u64, u64)>,
        /// The samples that the card's driver knows of as played.
        noticed: u64,
        /// How long the card takes to start (ms).
        starts_in: u64,
        /// The microphone's clock; the periods that its driver has not taken
        /// yet, by when they ended (ns), and when the next one ends; and the
        /// samples taken.
        clock: Clock,
        waiting: VecDeque<u64>,
        ends: u64,
        taken: u64,
        /// The periods taken that wait for their reference, by when they
        /// ended.
        pending: VecDeque<u64>,
        /// The cards' bursts (ms), and until when the computer is held up.
        burst: u64,
        held_up: u64,
        /// What the canceller got for each of the microphone's samples: which
        /// sample of the sound (none in silence), and by how many it was
        /// ahead of the one that was heard then.
        got: Vec<Option<(u64, i64)>>,
        /// From which of them on it was told that the echo may have moved.
        told: Vec<usize>,
    }

    impl Bench {
        fn new(burst: u64, seed: u64) -> Bench {
            Bench {
                now: START,
                rng: Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)),
                reference: Reference::new(RATE, 0),
                written: 0,
                played: 0,
                started: None,
                noticed: 0,
                starts_in: 4,
                clock: Clock::new(RATE),
                waiting: VecDeque::new(),
                ends: (START + 10) * MS,
                taken: 0,
                pending: VecDeque::new(),
                burst,
                held_up: 0,
                got: Vec::new(),
                told: Vec::new(),
            }
        }

        /// Runs for `ms`, while there is something to play or not.
        fn run(&mut self, ms: u64, plays: bool) {
            for _ in 0..ms {
                self.now += 1;
                self.play(plays);
                self.record();
            }
        }

        /// The microphone loses `ns` of sound.
        fn lose(&mut self, ns: u64) {
            self.ends += ns;
        }

        /// The card's driver is held up: the card plays the 60 ms that it
        /// has, and then nothing for `ms`, though there is more.
        fn run_dry(&mut self, ms: u64) {
            self.run(60, false);
            self.started = Some((self.now + ms, self.played));
            self.run(ms, false);
            self.reference.interrupted();
        }

        fn play(&mut self, plays: bool) {
            if let Some((at, from)) = self.started {
                self.played = (from + self.now.saturating_sub(at) * 16).min(self.written);
                let ran_out = self.played == self.written;
                // The driver looks now and then, and learns which periods had
                // been played a burst ago, or less.
                let behind = if ran_out { 0 } else { self.rng.up_to(self.burst + 10) * 16 };
                let whole = self.played.saturating_sub(behind) / PERIOD * PERIOD;
                if whole > self.noticed && (ran_out || self.now.is_multiple_of(10)) {
                    self.noticed = whole;
                    self.reference.played(whole, self.now * MS + self.rng.up_to(2 * MS));
                }
                if ran_out {
                    self.started = None;
                }
            }
            while plays && self.written < self.played + QUEUED * PERIOD {
                let period: Vec<i16> = (self.written..self.written + PERIOD).map(sound).collect();
                self.reference.push(&period, 1);
                self.started.get_or_insert((self.now + self.starts_in, self.written));
                self.written += PERIOD;
            }
        }

        fn record(&mut self) {
            while self.ends <= self.now * MS {
                self.waiting.push_back(self.ends);
                self.ends += 10 * MS;
            }
            if self.now < self.held_up || !self.now.is_multiple_of(self.burst) {
                return;
            }
            let late = self.rng.up_to(2 * MS);
            while let Some(end) = self.waiting.pop_front() {
                self.taken += PERIOD;
                self.clock.stamp(self.taken, self.now * MS + late);
                self.pending.push_back(end);
                self.cancel();
            }
        }

        /// Hands the canceller what it can have of the microphone's sound.
        fn cancel(&mut self) {
            let period = PERIOD as usize;
            while let Some(&end) = self.pending.front() {
                if self.reference.ready(self.clock.when(self.taken).unwrap(), period) < period {
                    return;
                }
                let first = self.taken - self.pending.len() as u64 * PERIOD;
                self.pending.pop_front();
                let mut out = [0i16; PERIOD as usize];
                if self.reference.read(self.clock.when(first).unwrap(), &mut out) {
                    self.told.push(self.got.len());
                }
                for (i, &v) in out.iter().enumerate() {
                    let heard = self.heard_at(end - (PERIOD - i as u64) * 62_500) as i64;
                    // (Of the samples that sound like this, the nearest.)
                    let which = (heard - (v as i64 - 1) + 15_000).div_euclid(30_000) * 30_000 + v as i64 - 1;
                    self.got.push((v != 0).then_some((which as u64, which - heard)));
                }
            }
        }

        /// The sample that was heard at `ns` (since the card last started).
        fn heard_at(&self, ns: u64) -> u64 {
            let Some((at, from)) = self.started else { return self.written };
            (from + ns.saturating_sub(at * MS) / 62_500).min(self.written)
        }

        /// From the `from`th sample on, how often the canceller got other
        /// sound than what follows the last (silence aside), and by how much
        /// it was ahead of what was heard, least and most (ms).
        fn result(&self, from: usize) -> (usize, i64, i64) {
            let got = self.got.iter().enumerate().skip(from).filter_map(|(at, got)| got.map(|(i, lead)| (at, i, lead)));
            let got: Vec<(usize, u64, i64)> = got.collect();
            let jumps: Vec<_> = got.windows(2).filter(|w| w[1].1 != w[0].1 + 1).collect();
            for w in &jumps {
                assert!(
                    self.told.iter().any(|&at| w[0].0 < at && at <= w[1].0),
                    "nobody told of the jump at {}",
                    w[1].0
                );
            }
            let lead = |f: fn(i64, i64) -> i64| got.iter().map(|&(.., lead)| lead).reduce(f).unwrap() / 16;
            (jumps.len(), lead(i64::min), lead(i64::max))
        }
    }

    #[test]
    fn a_clock_goes_by_its_least_late_stamp() {
        let mut rng = Rng(7);
        let mut clock = Clock::new(48_000);
        assert_eq!(clock.when(0), None);
        // Frame 0 is recorded at 3 s. The driver takes each period up to 25 ms
        // late, and now and then within a tenth of a millisecond.
        for period in 0..200u64 {
            let late = if period % 20 == 7 { rng.up_to(MS / 10) } else { MS + rng.up_to(24 * MS) };
            clock.stamp(period * 480, (3_000 + period * 10) * MS + late);
            let when = clock.when(period * 480).unwrap();
            assert!(period < 8 || when.abs_diff((3_000 + period * 10) * MS) <= MS / 10, "{period}: {when}");
        }
        // It loses 40 ms: half a second later the clock is right again.
        for period in 200..260u64 {
            clock.stamp(period * 480, (3_040 + period * 10) * MS + rng.up_to(MS / 10));
        }
        assert!(clock.when(260 * 480).unwrap().abs_diff(5_640 * MS) <= MS / 10);
        // It stops for ten seconds: right from the start.
        clock.stamp(261 * 480, 15_650 * MS);
        assert_eq!(clock.when(261 * 480), Some(15_650 * MS));
        // Nonsense from a driver is a wrong time, and nothing worse.
        for (frame, ns) in [(u64::MAX, 0), (0, u64::MAX), (u64::MAX, u64::MAX), (1 << 62, 1)] {
            clock.stamp(frame, ns);
            for frame in [0, 1 << 62, u64::MAX] {
                assert!(clock.when(frame).is_some());
            }
            let mut reference = Reference::new(48_000, u64::MAX);
            reference.push(&[5; 960], 2);
            for ns in [0, ns, u64::MAX] {
                reference.played(frame, ns);
                reference.read(u64::MAX - ns, &mut [0; 40]);
            }
        }
    }

    /// Runs `test` for a few benches that differ by chance.
    fn benches(burst: u64, test: impl Fn(Bench, &str)) {
        for seed in 1..=20 {
            test(Bench::new(burst, seed), &format!("bursts of {burst} ms, seed {seed}"));
        }
    }

    #[test]
    fn the_reference_runs_on_without_a_skip() {
        for burst in [10, 20, 40] {
            benches(burst, |mut bench, name| {
                bench.run(500, false);
                assert!(bench.got.iter().all(Option::is_none), "{name}");
                // It is put in step once, after half a second.
                bench.run(700, true);
                assert!(bench.result(0).0 <= 1, "{name}");
                let from = bench.got.len();
                bench.run(30_000, true);
                let (jumps, least, most) = bench.result(from);
                assert_eq!(jumps, 0, "{name}");
                assert!(least >= 15 && most <= 40, "{name}: ahead by {least} to {most} ms");
                // (With the first of it, and when it was put in step.)
                assert_eq!(bench.told.len(), 2, "{name}");
            });
        }
    }

    #[test]
    fn a_reference_out_of_step_is_moved_once() {
        benches(20, |mut bench, name| {
            // The microphone loses 10.67 ms every two seconds: the reference
            // falls behind by that much, and catches up now and then.
            bench.run(3_000, true);
            let from = bench.got.len();
            for _ in 0..9 {
                bench.lose(10_666_667);
                bench.run(2_000, true);
            }
            let (jumps, least, most) = bench.result(from);
            assert!((3..=6).contains(&jumps), "{name}: {jumps} jumps");
            assert!(least >= -3 && most <= 40, "{name}: ahead by {least} to {most} ms");
            // Lost at once, all that is a single step.
            let from = bench.got.len();
            bench.lose(96_000_000);
            bench.run(5_000, true);
            assert_eq!(bench.result(from).0, 1, "{name}");
            let (_, least, most) = bench.result(bench.got.len() - 16_000);
            assert!(least >= 10 && most <= 40, "{name}: ahead by {least} to {most} ms");
        });
    }

    #[test]
    fn a_pause_does_not_lose_the_reference() {
        // The sound stops for a moment, and the card runs dry (or nearly), or
        // for so long that the card's clock says nothing any more.
        benches(20, |mut bench, name| {
            bench.run(3_000, true);
            for pause in [30, 70, 90, 120, 200, 400, 3_000] {
                let from = bench.got.len();
                bench.run(pause, false);
                bench.run(2_000, true);
                let (jumps, least, most) = bench.result(from);
                assert!(jumps <= 1, "{name}: {jumps} jumps after {pause} ms");
                assert!(least >= -5 && most <= 80, "{name}: ahead by {least} to {most} ms after {pause} ms");
            }
            // A card that takes a while to start: once it plays, the reference
            // goes back to where it is.
            let from = bench.got.len();
            bench.run(3_000, false);
            bench.starts_in = 300;
            bench.run(1_100, true);
            assert_eq!(bench.result(from).0, 1, "{name}");
            let from = bench.got.len();
            bench.run(2_000, true);
            let (jumps, least, most) = bench.result(from);
            assert_eq!(jumps, 0, "{name}");
            assert!(least >= 15 && most <= 40, "{name}: ahead by {least} to {most} ms");
        });
    }

    #[test]
    fn the_microphone_waits_for_sound_that_is_not_written_yet() {
        benches(10, |mut bench, name| {
            bench.run(3_000, true);
            let (_, least, most) = bench.result(bench.got.len() - 16_000);
            // Nothing is written for so long that the card has less left to
            // play than the reference is ahead.
            for late in [50, 55, 60, 65] {
                let from = bench.got.len();
                bench.run(late, false);
                bench.run(1_000, true);
                assert_eq!(bench.result(from), (0, least, most), "{name}, {late} ms late");
            }
            assert_eq!(bench.told.len(), 2, "{name}");
            // Nothing more is written: the microphone does not wait for it.
            bench.run(200, false);
            assert!(bench.pending.is_empty(), "{name}");
        });
    }

    #[test]
    fn a_card_that_ran_dry_is_told_of() {
        benches(20, |mut bench, name| {
            bench.run(3_000, true);
            for silence in [10, 30, 100, 300, 700] {
                let told = bench.told.len();
                bench.run_dry(silence);
                let from = bench.got.len();
                // At once; and nothing is moved before its clock is sure.
                bench.run(450, true);
                assert_eq!(bench.told.len(), told + 1, "{name}: {silence} ms of silence");
                assert!(bench.told[told] <= from + 20 * 16, "{name}: {silence} ms of silence");
                bench.run(2_000, true);
                assert!(bench.told.len() <= told + 2, "{name}: {silence} ms of silence");
                let (_, least, most) = bench.result(bench.got.len() - 16_000);
                assert!(least >= 10 && most <= 60, "{name}: ahead by {least} to {most} ms after {silence} ms");
            }
        });
    }

    #[test]
    fn a_computer_that_is_held_up_does_not_move_the_reference() {
        benches(20, |mut bench, name| {
            // All that the microphone recorded in 0.8 s comes at once, and
            // seems to be recorded just now.
            bench.run(3_000, true);
            let from = bench.got.len();
            bench.held_up = bench.now + 800;
            bench.run(3_000, true);
            let (jumps, least, most) = bench.result(from);
            assert_eq!(jumps, 0, "{name}");
            assert!(least >= 15 && most <= 40, "{name}: ahead by {least} to {most} ms");
        });
    }
}
