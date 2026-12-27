// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Sample-rate conversion.
//!
//! [`Resampler`] is a polyphase windowed-sinc converter. For the common
//! rates the ratio `out / in` is reduced to `L / M` (44 100 → 48 000 is
//! 160 / 147) and every output sample uses the exact filter phase, so the
//! conversion has no timing jitter and never drifts. Very unusual ratios
//! fall back to 1024 phases selected from a 32.32 fixed-point position.
//!
//! The filter is a Kaiser-windowed sinc with 32 taps per phase (more when
//! downsampling), cut off just below the lower of the two Nyquist
//! frequencies. Coefficients are Q14 integers and every phase is normalised
//! to unity gain, so the inner loop is pure integer multiply-add — cheap
//! even under CPU emulation.
//!
//! The converter is streaming: [`Resampler::push`] appends input frames,
//! [`Resampler::pull`] produces as many output frames as the buffered input
//! allows, and [`Resampler::input_needed`] tells a mixer how much input it
//! must provide for a given amount of output.

use alloc::vec;
use alloc::vec::Vec;

use num_traits::Float;

/// Largest exact phase count before switching to approximate stepping.
const MAX_EXACT_PHASES: u32 = 1024;
/// Taps per phase when upsampling (or converting between equal-ish rates).
const BASE_TAPS: usize = 32;
/// Kaiser window shape parameter (about 85 dB stop-band attenuation).
const KAISER_BETA: f64 = 8.6;
/// Cut-off as a fraction of the lower Nyquist frequency.
const ROLLOFF: f64 = 0.94;

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Modified Bessel function of the first kind, order 0 (power series).
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, q) = (1.0f64, 1.0f64, x * x / 4.0);
    for k in 1..64 {
        term *= q / (k * k) as f64;
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

#[derive(Debug, Clone, Copy)]
enum Step {
    /// Exact: phase numerator `p` in `0..L`, advanced by `M` per output.
    Exact { l: u32, m: u32, p: u32 },
    /// Approximate: fractional position in 1/2^32 input frames.
    Approx { step: u64, frac: u64 },
    /// Equal rates: no filtering at all.
    Copy,
}

/// A streaming sample-rate converter for interleaved `i16` frames.
pub struct Resampler {
    channels: usize,
    in_rate: u32,
    out_rate: u32,
    taps: usize,
    phases: usize,
    /// `phases` x `taps` Q14 coefficients, each phase reversed so that tap
    /// `j` multiplies input frame `newest - taps + 1 + j`.
    coeffs: Vec<i16>,
    step: Step,
    /// Buffered input frames (interleaved).
    buf: Vec<i16>,
    /// Index (frames) into `buf` of the newest input frame of the next
    /// output.
    newest: usize,
}

impl core::fmt::Debug for Resampler {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "Resampler({} -> {} Hz, {} ch, {} phases x {} taps)",
            self.in_rate, self.out_rate, self.channels, self.phases, self.taps
        )
    }
}

impl Resampler {
    /// A converter from `in_rate` to `out_rate` for `channels` channels.
    pub fn new(in_rate: u32, out_rate: u32, channels: usize) -> Resampler {
        let (in_rate, out_rate, channels) = (in_rate.max(1), out_rate.max(1), channels.max(1));
        if in_rate == out_rate {
            return Resampler {
                channels,
                in_rate,
                out_rate,
                taps: 1,
                phases: 1,
                coeffs: vec![1 << 14],
                step: Step::Copy,
                buf: Vec::new(),
                newest: 0,
            };
        }
        let g = gcd(in_rate, out_rate);
        let (l, m) = (out_rate / g, in_rate / g);
        let (phases, step) = if l <= MAX_EXACT_PHASES {
            (l as usize, Step::Exact { l, m, p: 0 })
        } else {
            let step = ((in_rate as u64) << 32) / out_rate as u64;
            (MAX_EXACT_PHASES as usize, Step::Approx { step, frac: 0 })
        };
        let ratio = in_rate as f64 / out_rate as f64;
        let mut taps = BASE_TAPS;
        if ratio > 1.0 {
            taps = ((BASE_TAPS as f64 * ratio) as usize).next_multiple_of(2).min(128);
        }
        let coeffs = design(phases, taps, ratio);
        let mut r = Resampler { channels, in_rate, out_rate, taps, phases, coeffs, step, buf: Vec::new(), newest: 0 };
        r.reset();
        r
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn in_rate(&self) -> u32 {
        self.in_rate
    }

    pub fn out_rate(&self) -> u32 {
        self.out_rate
    }

    /// True when the rates are equal and samples are copied unchanged.
    pub fn is_passthrough(&self) -> bool {
        matches!(self.step, Step::Copy)
    }

    /// Forgets all buffered input (e.g. after a seek).
    pub fn reset(&mut self) {
        self.buf.clear();
        match &mut self.step {
            Step::Copy => self.newest = 0,
            Step::Exact { p, .. } => {
                *p = 0;
                // Start with taps - 1 frames of silent history.
                self.buf.resize((self.taps - 1) * self.channels, 0);
                self.newest = self.taps - 1;
            }
            Step::Approx { frac, .. } => {
                *frac = 0;
                self.buf.resize((self.taps - 1) * self.channels, 0);
                self.newest = self.taps - 1;
            }
        }
    }

    /// Frames buffered beyond the history the filter needs.
    pub fn buffered(&self) -> usize {
        (self.buf.len() / self.channels).saturating_sub(self.newest)
    }

    /// Delay introduced by the filter, in input frames.
    pub fn delay_frames(&self) -> usize {
        if self.is_passthrough() { 0 } else { self.taps / 2 }
    }

    /// Input frames that must still be pushed before `out_frames` more
    /// output frames can be pulled.
    pub fn input_needed(&self, out_frames: usize) -> usize {
        if out_frames == 0 {
            return 0;
        }
        let have = self.buf.len() / self.channels;
        let last = match self.step {
            Step::Copy => self.newest + out_frames - 1,
            Step::Exact { l, m, p } => {
                self.newest + ((p as u64 + (out_frames as u64 - 1) * m as u64) / l as u64) as usize
            }
            Step::Approx { step, frac } => {
                self.newest + ((frac as u128 + (out_frames as u128 - 1) * step as u128) >> 32) as usize
            }
        };
        (last + 1).saturating_sub(have)
    }

    /// Appends interleaved input frames.
    pub fn push(&mut self, input: &[i16]) {
        let n = input.len() - input.len() % self.channels;
        self.buf.extend_from_slice(&input[..n]);
    }

    /// Appends `frames` frames of silence (to play out what the filter
    /// holds at the end of a stream).
    pub fn push_silence(&mut self, frames: usize) {
        self.buf.resize(self.buf.len() + frames * self.channels, 0);
    }

    /// Produces up to `out.len() / channels` frames; returns the number of
    /// frames written.
    pub fn pull(&mut self, out: &mut [i16]) -> usize {
        let ch = self.channels;
        let want = out.len() / ch;
        let have = self.buf.len() / ch;
        let mut produced = 0;
        if let Step::Copy = self.step {
            let n = want.min(have - self.newest);
            out[..n * ch].copy_from_slice(&self.buf[self.newest * ch..(self.newest + n) * ch]);
            self.newest += n;
            produced = n;
        } else {
            let taps = self.taps;
            while produced < want && self.newest < have {
                let phase = match self.step {
                    Step::Exact { p, .. } => p as usize,
                    Step::Approx { frac, .. } => ((frac >> 22) as usize).min(self.phases - 1),
                    Step::Copy => 0,
                };
                let c = &self.coeffs[phase * taps..phase * taps + taps];
                let start = (self.newest + 1 - taps) * ch;
                let x = &self.buf[start..start + taps * ch];
                let o = &mut out[produced * ch..produced * ch + ch];
                if ch == 1 {
                    let mut acc = 0i32;
                    for (k, &v) in c.iter().zip(x) {
                        acc += *k as i32 * v as i32;
                    }
                    o[0] = ((acc + (1 << 13)) >> 14).clamp(-32768, 32767) as i16;
                } else if ch == 2 {
                    let (mut l, mut r) = (0i32, 0i32);
                    for (k, f) in c.iter().zip(x.as_chunks::<2>().0) {
                        l += *k as i32 * f[0] as i32;
                        r += *k as i32 * f[1] as i32;
                    }
                    o[0] = ((l + (1 << 13)) >> 14).clamp(-32768, 32767) as i16;
                    o[1] = ((r + (1 << 13)) >> 14).clamp(-32768, 32767) as i16;
                } else {
                    for (cc, ov) in o.iter_mut().enumerate() {
                        let mut acc = 0i32;
                        for (j, k) in c.iter().enumerate() {
                            acc += *k as i32 * x[j * ch + cc] as i32;
                        }
                        *ov = ((acc + (1 << 13)) >> 14).clamp(-32768, 32767) as i16;
                    }
                }
                produced += 1;
                match &mut self.step {
                    Step::Exact { l, m, p } => {
                        *p += *m;
                        while *p >= *l {
                            *p -= *l;
                            self.newest += 1;
                        }
                    }
                    Step::Approx { step, frac } => {
                        *frac += *step;
                        self.newest += (*frac >> 32) as usize;
                        *frac &= 0xFFFF_FFFF;
                    }
                    Step::Copy => {}
                }
            }
        }
        // Drop input that no future output needs (keep taps - 1 frames).
        let keep_from = self.newest.saturating_sub(self.taps - 1).min(have);
        if keep_from > 0 && keep_from * ch >= 1024 {
            self.buf.drain(..keep_from * ch);
            self.newest -= keep_from;
        }
        produced
    }

    /// Converts a whole buffer in one go (convenience for offline use).
    pub fn process_all(in_rate: u32, out_rate: u32, channels: usize, input: &[i16]) -> Vec<i16> {
        let mut r = Resampler::new(in_rate, out_rate, channels);
        let frames_in = input.len() / channels.max(1);
        let frames_out = (frames_in as u64 * out_rate as u64 / in_rate.max(1) as u64) as usize;
        r.push(input);
        // Flush the filter delay with silence.
        r.push(&vec![0i16; r.delay_frames() * channels.max(1)]);
        let mut out = vec![0i16; frames_out * channels.max(1)];
        // Skip the filter delay so that output is aligned with the input.
        let skip = (r.delay_frames() as u64 * out_rate as u64 / in_rate.max(1) as u64) as usize;
        let mut scratch = vec![0i16; skip * channels.max(1)];
        r.pull(&mut scratch);
        let n = r.pull(&mut out);
        out.truncate(n * channels.max(1));
        out
    }
}

/// Designs the polyphase filter bank (Q14, each phase normalised to 1.0).
fn design(phases: usize, taps: usize, ratio: f64) -> Vec<i16> {
    let len = phases * taps;
    // Cut-off relative to the upsampled rate (phases x input rate).
    let fc = 0.5 * ROLLOFF * if ratio > 1.0 { 1.0 / ratio } else { 1.0 } / phases as f64;
    let center = (len as f64 - 1.0) / 2.0;
    let i0_beta = bessel_i0(KAISER_BETA);
    let proto: Vec<f64> = (0..len)
        .map(|q| {
            let x = q as f64 - center;
            let arg = 2.0 * fc * x;
            let sinc = if arg.abs() < 1e-12 {
                1.0
            } else {
                Float::sin(core::f64::consts::PI * arg) / (core::f64::consts::PI * arg)
            };
            let r = x / (center + 0.5);
            let w = bessel_i0(KAISER_BETA * Float::sqrt((1.0 - r * r).max(0.0))) / i0_beta;
            sinc * w
        })
        .collect();
    let mut out = vec![0i16; len];
    for p in 0..phases {
        // Phase p uses h[m * phases + p] for input frame newest - m.
        let sum: f64 = (0..taps).map(|m| proto[m * phases + p]).sum();
        let scale = if sum.abs() > 1e-9 { 16384.0 / sum } else { 0.0 };
        let mut q: Vec<i32> = (0..taps).map(|m| Float::round(proto[m * phases + p] * scale) as i32).collect();
        // Fix rounding so the phase sums to exactly 16384 (unity gain).
        let err = 16384 - q.iter().sum::<i32>();
        if let Some(mid) = q.get_mut(taps / 2) {
            *mid += err;
        }
        for m in 0..taps {
            // Reverse: tap j multiplies frame newest - (taps - 1 - j).
            out[p * taps + (taps - 1 - m)] = q[m].clamp(-32768, 32767) as i16;
        }
    }
    out
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/audio/resample/tests.rs"]
mod tests;
