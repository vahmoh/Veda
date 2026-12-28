// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! An SBC decoder (B.6), for the tests: what an A2DP sink makes of the
//! encoder's frames. It checks every frame as a sink would (the syncword,
//! the shape, the bitpool, the CRC, the length) and runs the synthesis
//! filter bank of the specification's flow (Figure 8.3).

use alloc::vec::Vec;

use super::tables::{PROTO_4_40, PROTO_8_80};
use super::{Allocation, ChannelMode, Config, Frequency, SYNCWORD, SbcError, allocate};

impl Config {
    /// The configuration a frame's second and third header bytes say.
    pub(super) fn from_header(b1: u8, bitpool: u8) -> Config {
        Config {
            frequency: Frequency::from_code(b1 >> 6),
            blocks: ((b1 >> 4) & 3) * 4 + 4,
            mode: ChannelMode::from_code(b1 >> 2),
            allocation: if b1 & 2 != 0 { Allocation::Snr } else { Allocation::Loudness },
            subbands: if b1 & 1 != 0 { 8 } else { 4 },
            bitpool,
        }
    }
}

/// Reads bits from a frame, most significant first.
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> BitReader<'a> {
        BitReader { data, pos: 0 }
    }

    /// Reads `n` bits (up to 16); `None` past the end.
    fn get(&mut self, n: u32) -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            let byte = *self.data.get(self.pos / 8)?;
            v = (v << 1) | ((byte >> (7 - self.pos % 8)) & 1) as u32;
            self.pos += 1;
        }
        Some(v)
    }
}

pub struct Decoder {
    /// Each channel's synthesis history (the flow's V), the newest first.
    v: [[f32; 160]; 2],
    /// The synthesis matrix, `cos((sb + 1/2)(k + M/2)π/M)` by sum and
    /// subband, for the subbands of `subbands`.
    matrix: [[f32; 8]; 16],
    subbands: usize,
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder { v: [[0.0; 160]; 2], matrix: [[0.0; 8]; 16], subbands: 0 }
    }

    /// Decodes the frame `data` starts with, appending its samples (the
    /// channels interleaved) to `out`. Returns the frame's configuration
    /// and length.
    pub fn decode(&mut self, data: &[u8], out: &mut Vec<i16>) -> Result<(Config, usize), SbcError> {
        if data.len() < 4 || data[0] != SYNCWORD {
            return Err(SbcError::NotAFrame);
        }
        let c = Config::from_header(data[1], data[2]);
        c.check()?;
        let len = c.frame_length();
        if data.len() < len {
            return Err(SbcError::Truncated);
        }
        let (m, channels, blocks) = (c.subbands as usize, c.channels(), c.blocks as usize);
        let mut r = BitReader::new(&data[..len]);
        r.pos = 32;
        let mut join = 0u8;
        if c.mode == ChannelMode::JointStereo {
            for sb in 0..m {
                join |= (r.get(1).ok_or(SbcError::Truncated)? as u8) << sb;
            }
            // The last subband is never joined.
            join &= !(1 << (m - 1));
        }
        let mut scale_factors = [[0u8; 8]; 2];
        for sfs in scale_factors.iter_mut().take(channels) {
            for sf in sfs.iter_mut().take(m) {
                *sf = r.get(4).ok_or(SbcError::Truncated)? as u8;
            }
        }
        if super::encoder::check(data, r.pos) != data[3] {
            return Err(SbcError::BadCrc);
        }
        let mut bits = [[0u8; 8]; 2];
        allocate(&c, &scale_factors, &mut bits);
        let mut samples = [[[0f32; 8]; 2]; 16];
        for block in samples.iter_mut().take(blocks) {
            for ch in 0..channels {
                for sb in 0..m {
                    let b = bits[ch][sb] as u32;
                    if b == 0 {
                        continue;
                    }
                    let q = r.get(b).ok_or(SbcError::Truncated)? as f32;
                    let levels = ((1u32 << b) - 1) as f32;
                    let scale = (2u32 << scale_factors[ch][sb]) as f32;
                    block[ch][sb] = scale * ((q * 2.0 + 1.0) / levels - 1.0);
                }
            }
            let (left, right) = block.split_at_mut(1);
            for (sb, (l, r)) in left[0].iter_mut().zip(right[0].iter_mut()).enumerate().take(m) {
                if join & (1 << sb) != 0 {
                    let (mid, side) = (*l, *r);
                    *l = mid + side;
                    *r = mid - side;
                }
            }
        }
        if self.subbands != m {
            self.set_subbands(m);
        }
        let start = out.len();
        out.resize(start + blocks * m * channels, 0);
        for (blk, block) in samples.iter().enumerate().take(blocks) {
            for ch in 0..channels {
                let mut pcm = [0f32; 8];
                self.synthesise(ch, &block[ch], &mut pcm[..m]);
                for (j, s) in pcm.iter().enumerate().take(m) {
                    out[start + (blk * m + j) * channels + ch] = s.round().clamp(-32768.0, 32767.0) as i16;
                }
            }
        }
        Ok((c, len))
    }

    fn set_subbands(&mut self, m: usize) {
        self.subbands = m;
        self.v = [[0.0; 160]; 2];
        for (k, row) in self.matrix.iter_mut().enumerate().take(2 * m) {
            for (sb, c) in row.iter_mut().enumerate().take(m) {
                let angle = (sb as f64 + 0.5) * (k as f64 + m as f64 / 2.0) * core::f64::consts::PI / m as f64;
                *c = libm::cos(angle) as f32;
            }
        }
    }

    /// Turns one block of a channel's subband samples into `pcm.len()`
    /// audio samples, in time order.
    fn synthesise(&mut self, ch: usize, samples: &[f32; 8], pcm: &mut [f32]) {
        let m = self.subbands;
        let v = &mut self.v[ch];
        v.copy_within(0..18 * m, 2 * m);
        for (k, vk) in v.iter_mut().enumerate().take(2 * m) {
            *vk = (0..m).map(|sb| self.matrix[k][sb] * samples[sb]).sum();
        }
        let window: &[f32] = if m == 8 { &PROTO_8_80 } else { &PROTO_4_40 };
        for (j, out) in pcm.iter_mut().enumerate().take(m) {
            let mut acc = 0f32;
            for i in 0..5 {
                acc += v[4 * m * i + j] * window[2 * m * i + j];
                acc += v[4 * m * i + 3 * m + j] * window[2 * m * i + m + j];
            }
            *out = acc * -(m as f32);
        }
    }
}
