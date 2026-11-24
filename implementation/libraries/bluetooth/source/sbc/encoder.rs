// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The SBC encoder (B.7): the analysis filter bank, scale factors, the
//! choice of joint stereo, the bit allocation, quantization and the frame.
//!
//! The filter bank follows the specification's flow (Figure 8.5): each
//! block shifts the subbands' worth of new samples into a history of ten
//! times as many, windows it with the prototype, folds the windowed history
//! into twice the subbands' partial sums, and a cosine matrix turns those
//! into one sample per subband. It runs in `f32`, a few dozen
//! multiplications a sample: SBC at 48 kHz stereo takes a few million a
//! second.

use super::tables::{PROTO_4_40, PROTO_8_80};
use super::{BitWriter, ChannelMode, Config, SYNCWORD, SbcError, allocate, crc8};

/// The longest history of a channel: ten blocks of eight subbands.
const HISTORY: usize = 80;

pub struct Encoder {
    config: Config,
    /// Each channel's latest `10 * subbands` samples, the newest first (the
    /// flow's X).
    history: [[f32; HISTORY]; 2],
    /// The analysis matrix, `cos((sb + 1/2)(k - M/2)π/M)` by subband and
    /// partial sum.
    matrix: [[f32; 16]; 8],
    /// The frame's subband samples, by block, channel and subband.
    samples: [[[f32; 8]; 2]; 16],
}

impl Encoder {
    /// An encoder of frames of `config`, from silence.
    pub fn new(config: Config) -> Result<Encoder, SbcError> {
        config.check()?;
        let m = config.subbands as usize;
        let mut matrix = [[0f32; 16]; 8];
        for (sb, row) in matrix.iter_mut().enumerate().take(m) {
            for (k, c) in row.iter_mut().enumerate().take(2 * m) {
                let angle = (sb as f64 + 0.5) * (k as f64 - m as f64 / 2.0) * core::f64::consts::PI / m as f64;
                *c = libm::cos(angle) as f32;
            }
        }
        Ok(Encoder { config, history: [[0.0; HISTORY]; 2], matrix, samples: [[[0.0; 8]; 2]; 16] })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Codes the frames from now on with `bitpool` bits a block (a lower
    /// one for a link that cannot carry the rate); decoders follow it, as
    /// every frame says its own.
    pub fn set_bitpool(&mut self, bitpool: u8) -> Result<(), SbcError> {
        let config = Config { bitpool, ..self.config };
        config.check()?;
        self.config = config;
        Ok(())
    }

    /// Codes one frame of `pcm` (the frame's samples, its channels
    /// interleaved) into `out`; returns the frame's length.
    pub fn encode(&mut self, pcm: &[i16], out: &mut [u8]) -> Result<usize, SbcError> {
        let c = self.config;
        let (m, channels, blocks) = (c.subbands as usize, c.channels(), c.blocks as usize);
        if pcm.len() < c.samples() * channels {
            return Err(SbcError::ShortInput);
        }
        let len = c.frame_length();
        if out.len() < len {
            return Err(SbcError::ShortOutput);
        }
        for blk in 0..blocks {
            for ch in 0..channels {
                self.analyse(blk, ch, |i| pcm[(blk * m + i) * channels + ch]);
            }
        }
        let mut scale_factors = [[0u8; 8]; 2];
        for (ch, sfs) in scale_factors.iter_mut().enumerate().take(channels) {
            for (sb, sf) in sfs.iter_mut().enumerate().take(m) {
                *sf = scale_factor(self.samples[..blocks].iter().map(|b| b[ch][sb]));
            }
        }
        let join = if c.mode == ChannelMode::JointStereo { self.join(&mut scale_factors) } else { 0 };
        let mut bits = [[0u8; 8]; 2];
        allocate(&c, &scale_factors, &mut bits);

        let frame = &mut out[..len];
        frame.fill(0);
        let mut w = BitWriter::new(frame);
        let header = c.header();
        w.put(SYNCWORD as u32, 8);
        w.put(header[0] as u32, 8);
        w.put(header[1] as u32, 8);
        // The check, filled in once what it covers is written.
        w.put(0, 8);
        if c.mode == ChannelMode::JointStereo {
            // join[0] first; the last subband's bit is never set (RFU).
            for sb in 0..m {
                w.put(((join >> sb) & 1) as u32, 1);
            }
        }
        for sfs in scale_factors.iter().take(channels) {
            for &sf in sfs.iter().take(m) {
                w.put(sf as u32, 4);
            }
        }
        let checked_end = w.pos;
        for block in self.samples.iter().take(blocks) {
            for ch in 0..channels {
                for sb in 0..m {
                    let b = bits[ch][sb] as u32;
                    if b != 0 {
                        w.put(quantize(block[ch][sb], scale_factors[ch][sb], b), b);
                    }
                }
            }
        }
        frame[3] = check(frame, checked_end);
        Ok(len)
    }

    /// Runs the analysis filter over the next block of channel `ch`, whose
    /// samples `sample` gives in time order: subband samples for block
    /// `blk`.
    fn analyse(&mut self, blk: usize, ch: usize, sample: impl Fn(usize) -> i16) {
        let m = self.config.subbands as usize;
        let l = 10 * m;
        let x = &mut self.history[ch];
        x.copy_within(0..l - m, m);
        for i in 0..m {
            x[m - 1 - i] = sample(i) as f32;
        }
        let window: &[f32] = if m == 8 { &PROTO_8_80 } else { &PROTO_4_40 };
        let mut y = [0f32; 16];
        for (i, yi) in y.iter_mut().enumerate().take(2 * m) {
            let mut acc = 0f32;
            let mut j = i;
            while j < l {
                acc += window[j] * x[j];
                j += 2 * m;
            }
            *yi = acc;
        }
        for (sb, out) in self.samples[blk][ch].iter_mut().enumerate().take(m) {
            let row = &self.matrix[sb];
            *out = (0..2 * m).map(|k| row[k] * y[k]).sum();
        }
    }

    /// Joint stereo: codes as sum and difference each subband (but the
    /// last) whose scale factors that makes smaller (B.7.3). Returns the
    /// subbands joined, as bits.
    fn join(&mut self, scale_factors: &mut [[u8; 8]; 2]) -> u8 {
        let (m, blocks) = (self.config.subbands as usize, self.config.blocks as usize);
        let mut join = 0u8;
        for sb in 0..m - 1 {
            let mid = |b: &[[f32; 8]; 2]| (b[0][sb] + b[1][sb]) * 0.5;
            let side = |b: &[[f32; 8]; 2]| (b[0][sb] - b[1][sb]) * 0.5;
            let sf_mid = scale_factor(self.samples[..blocks].iter().map(mid));
            let sf_side = scale_factor(self.samples[..blocks].iter().map(side));
            if scale_factors[0][sb] as u32 + scale_factors[1][sb] as u32 > sf_mid as u32 + sf_side as u32 {
                join |= 1 << sb;
                scale_factors[0][sb] = sf_mid;
                scale_factors[1][sb] = sf_side;
                for b in self.samples[..blocks].iter_mut() {
                    let (l, r) = (b[0][sb], b[1][sb]);
                    b[0][sb] = (l + r) * 0.5;
                    b[1][sb] = (l - r) * 0.5;
                }
            }
        }
        join
    }
}

/// The smallest scale factor (0 to 15) whose scale, 2^(sf + 1), is above
/// every one of `samples` in magnitude: the 16-bit input's subbands need
/// no more than 15.
fn scale_factor(samples: impl Iterator<Item = f32>) -> u8 {
    let max = samples.fold(0f32, |m, s| m.max(s.abs()));
    let mut sf = 0;
    while sf < 15 && max >= (2u32 << sf) as f32 {
        sf += 1;
    }
    sf
}

/// A subband sample quantized to `bits` bits by its scale factor (B.7.5).
fn quantize(sample: f32, scale_factor: u8, bits: u32) -> u32 {
    let levels = (1u32 << bits) - 1;
    let scale = (2u32 << scale_factor) as f32;
    let v = (sample / scale + 1.0) * levels as f32 * 0.5;
    // Truncated: `v` is not negative but for a sample beyond the scale.
    (v as i32).clamp(0, levels as i32) as u32
}

/// The check of a frame (`frame[3]`): over the header's second and third
/// bytes, and from the fifth byte to `end` (a bit position), which holds
/// the joint stereo bits and the scale factors.
pub(super) fn check(frame: &[u8], end: usize) -> u8 {
    // The covered bits, contiguous: the two header bytes, then the rest.
    let mut covered = [0u8; 2 + 1 + 16];
    covered[0] = frame[1];
    covered[1] = frame[2];
    let rest = end - 32;
    for i in 0..rest {
        let bit = (frame[4 + i / 8] >> (7 - i % 8)) & 1;
        covered[2 + i / 8] |= bit << (7 - i % 8);
    }
    crc8(&covered, 16 + rest)
}
