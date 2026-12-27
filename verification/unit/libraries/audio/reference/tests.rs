// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::reference`.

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
            assert!(self.told.iter().any(|&at| w[0].0 < at && at <= w[1].0), "nobody told of the jump at {}", w[1].0);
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
