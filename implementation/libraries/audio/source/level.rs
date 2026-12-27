// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Signal levels for meters and animations.
//!
//! [`rms_dbfs`] measures a block of 16-bit samples (relative to full
//! scale: a full-scale square wave is 0 dBFS RMS), and [`normalize`] maps a
//! level to 0..=1 for an animation. [`LevelMeter`] smooths the RMS level
//! with meter ballistics and holds the peak for a moment, which suits a
//! circle that pulses with a voice: the level rises like an RMS detector
//! (smoothing the mean square, so a syllable shows within a block or two)
//! and falls evenly on a decibel scale, so the circle shrinks between
//! syllables instead of lingering. The sums are integer arithmetic; a few
//! transcendental functions per block.

use num_traits::Float;

/// The level reported for silence, in dBFS.
pub const SILENCE_DB: f32 = -120.0;

/// Mean square and peak magnitude of a block (`0.0`, `0` when empty).
fn measure(samples: &[i16]) -> (f32, u32) {
    let (mut sum, mut peak) = (0u64, 0u32);
    for &s in samples {
        let v = (s as i32).unsigned_abs();
        sum += (v * v) as u64;
        peak = peak.max(v);
    }
    let mean = if samples.is_empty() { 0.0 } else { sum as f64 / samples.len() as f64 };
    ((mean / (32768.0 * 32768.0)) as f32, peak)
}

/// Power ratio to dB, with silence at [`SILENCE_DB`].
fn power_db(p: f32) -> f32 {
    if p > 1e-12 { (10.0 * Float::log10(p)).max(SILENCE_DB) } else { SILENCE_DB }
}

/// dB to a power ratio, with [`SILENCE_DB`] and below as `0.0`.
fn db_power(db: f32) -> f32 {
    if db > SILENCE_DB { Float::powf(10.0, db / 10.0) } else { 0.0 }
}

/// `x` limited to `lo..=hi`, with NaN as `lo`.
fn limit(x: f32, lo: f32, hi: f32) -> f32 {
    if x.is_nan() { lo } else { x.clamp(lo, hi) }
}

/// The one-pole smoothing coefficient for a step of `dt` seconds with time
/// constant `tau` (a step response for `tau == 0`).
fn smoothing(dt: f32, tau: f32) -> f32 {
    if tau > 0.0 { 1.0 - Float::exp(-dt / tau) } else { 1.0 }
}

/// The RMS level of `samples` in dBFS ([`SILENCE_DB`] for silence or an
/// empty block).
pub fn rms_dbfs(samples: &[i16]) -> f32 {
    power_db(measure(samples).0)
}

/// A level in dBFS mapped linearly to 0..=1: `floor_db` and below to 0,
/// `ceiling_db` and above to 1 (for animations).
pub fn normalize(db: f32, floor_db: f32, ceiling_db: f32) -> f32 {
    let span = ceiling_db - floor_db;
    if span.is_nan() || span <= 0.0 || db.is_nan() {
        return 0.0;
    }
    ((db - floor_db) / span).clamp(0.0, 1.0)
}

/// A level meter with attack, release and peak hold (see the module
/// documentation).
///
/// ```
/// use audio::level::LevelMeter;
///
/// let mut meter = LevelMeter::new(16_000);
/// meter.process(&[8_000i16; 160]);
/// assert!(meter.level_db() > -20.0 && meter.level_db() < -12.0);
/// assert!(meter.normalized() > 0.5);
/// ```
#[derive(Debug, Clone)]
pub struct LevelMeter {
    rate: u32,
    /// Smoothed RMS level and held peak in dBFS.
    level_db: f32,
    peak_db: f32,
    /// Seconds since the peak was last raised.
    peak_age: f32,
    attack_s: f32,
    release_s: f32,
    hold_s: f32,
    floor_db: f32,
    ceiling_db: f32,
}

impl LevelMeter {
    /// A meter for `rate` Hz with a 10 ms attack, a 300 ms release and a 1 s
    /// peak hold, mapping -60..0 dBFS to 0..1.
    pub fn new(rate: u32) -> LevelMeter {
        LevelMeter {
            rate: rate.max(1),
            level_db: SILENCE_DB,
            peak_db: SILENCE_DB,
            peak_age: 0.0,
            attack_s: 0.01,
            release_s: 0.3,
            hold_s: 1.0,
            floor_db: -60.0,
            ceiling_db: 0.0,
        }
    }

    /// Sets the attack time constant (of the mean square) and the release
    /// time constant (of the level in dB), in seconds; 0 follows each block.
    pub fn set_ballistics(&mut self, attack_s: f32, release_s: f32) {
        self.attack_s = limit(attack_s, 0.0, 10.0);
        self.release_s = limit(release_s, 0.0, 10.0);
    }

    /// Sets the levels that [`normalized`](LevelMeter::normalized) maps to
    /// 0 and to 1 (default -60 and 0 dBFS). In silence the level settles
    /// 20 dB below the floor.
    pub fn set_range(&mut self, floor_db: f32, ceiling_db: f32) {
        self.floor_db = limit(floor_db, SILENCE_DB, -1.0);
        self.ceiling_db = limit(ceiling_db, self.floor_db + 1.0, 0.0);
    }

    /// Back to silence.
    pub fn reset(&mut self) {
        self.level_db = SILENCE_DB;
        self.peak_db = SILENCE_DB;
        self.peak_age = 0.0;
    }

    /// Adds a block of samples and returns the smoothed level in dBFS.
    pub fn process(&mut self, samples: &[i16]) -> f32 {
        if samples.is_empty() {
            return self.level_db;
        }
        let (power, peak) = measure(samples);
        let dt = samples.len() as f32 / self.rate as f32;
        let block_db = power_db(power);
        if block_db > self.level_db {
            // Attack: smooth the mean square, like an RMS detector.
            let current = db_power(self.level_db);
            self.level_db = power_db(current + smoothing(dt, self.attack_s) * (power - current));
        } else {
            // Release: fall in dB towards the block's level, but no further
            // than 20 dB below the display floor, so that the level leaves
            // the display within a few time constants whatever the noise.
            let target = block_db.max((self.floor_db - 20.0).max(SILENCE_DB)).min(self.level_db);
            self.level_db += smoothing(dt, self.release_s) * (target - self.level_db);
        }
        let p = peak as f32 / 32768.0;
        let p_db = power_db(p * p);
        if p_db >= self.peak_db {
            self.peak_db = p_db;
            self.peak_age = 0.0;
        } else {
            self.peak_age += dt;
            if self.peak_age > self.hold_s {
                // Fall at 20 dB per second after the hold.
                self.peak_db = (self.peak_db - 20.0 * dt).max(p_db);
            }
        }
        self.level_db
    }

    /// The smoothed RMS level in dBFS.
    pub fn level_db(&self) -> f32 {
        self.level_db
    }

    /// The held peak level in dBFS.
    pub fn peak_db(&self) -> f32 {
        self.peak_db
    }

    /// The smoothed level mapped linearly in dB to 0..=1 (the floor to the
    /// ceiling: see [`LevelMeter::set_range`]), for animations.
    pub fn normalized(&self) -> f32 {
        normalize(self.level_db(), self.floor_db, self.ceiling_db)
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/audio/level/tests.rs"]
mod tests;
