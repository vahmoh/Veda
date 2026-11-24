// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! SBC, the low complexity subband codec every A2DP device speaks (A2DP
//! 1.4.1, Appendix B): what a frame holds ([`Config`]), and the encoder of
//! an A2DP source ([`Encoder`]).
//!
//! A frame codes `blocks` × `subbands` samples of each channel: a polyphase
//! filter bank splits the audio into 4 or 8 subbands, each subband's
//! samples share a scale factor (a power of two), the bitpool's bits are
//! shared out between the subbands by their scale factors (the same
//! procedure on both sides, so it is not sent), and each sample is
//! quantized to its subband's bits. In joint stereo a subband may carry the
//! sum and the difference of the channels instead of the channels.
//!
//! Every SBC decoder decodes what this encoder makes: the tests decode it
//! with a decoder written from the specification, and that decoder decodes
//! frames BlueZ's reference library encoded.

mod encoder;
mod tables;

#[cfg(test)]
pub(crate) mod decoder;
#[cfg(test)]
pub(crate) mod tests;

pub use encoder::Encoder;

/// The first byte of every frame.
pub const SYNCWORD: u8 = 0x9C;

/// The most a subband's samples take, in bits.
const MAX_BITS: u8 = 16;

/// A2DP's bounds on the bitpool (4.3.2.6).
pub const MIN_BITPOOL: u8 = 2;
pub const MAX_BITPOOL: u8 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Frequency {
    Hz16000 = 0,
    Hz32000 = 1,
    Hz44100 = 2,
    Hz48000 = 3,
}

impl Frequency {
    pub const fn hz(self) -> u32 {
        match self {
            Frequency::Hz16000 => 16_000,
            Frequency::Hz32000 => 32_000,
            Frequency::Hz44100 => 44_100,
            Frequency::Hz48000 => 48_000,
        }
    }

    /// The frequency coded as `code` (two bits) in a frame's header.
    pub const fn from_code(code: u8) -> Frequency {
        match code & 3 {
            0 => Frequency::Hz16000,
            1 => Frequency::Hz32000,
            2 => Frequency::Hz44100,
            _ => Frequency::Hz48000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChannelMode {
    Mono = 0,
    /// Two channels, each with a bitpool of its own.
    DualChannel = 1,
    /// Two channels sharing a bitpool.
    Stereo = 2,
    /// Two channels sharing a bitpool, each subband carrying either the
    /// channels or their sum and difference.
    JointStereo = 3,
}

impl ChannelMode {
    pub const fn channels(self) -> usize {
        match self {
            ChannelMode::Mono => 1,
            _ => 2,
        }
    }

    pub const fn from_code(code: u8) -> ChannelMode {
        match code & 3 {
            0 => ChannelMode::Mono,
            1 => ChannelMode::DualChannel,
            2 => ChannelMode::Stereo,
            _ => ChannelMode::JointStereo,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            ChannelMode::Mono => "mono",
            ChannelMode::DualChannel => "dual channel",
            ChannelMode::Stereo => "stereo",
            ChannelMode::JointStereo => "joint stereo",
        }
    }
}

/// How the bitpool is shared out between the subbands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Allocation {
    /// By loudness: the scale factors weighted by how the ear hears each
    /// subband (the one A2DP requires).
    Loudness = 0,
    /// By the scale factors alone.
    Snr = 1,
}

/// Why a frame could not be made or read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SbcError {
    /// Blocks are 4, 8, 12 or 16; subbands 4 or 8.
    BadShape,
    /// The bitpool is outside what the mode and subbands allow.
    BadBitpool,
    /// Fewer samples were given than a frame codes.
    ShortInput,
    /// The output has no room for the frame.
    ShortOutput,
    /// The data does not start with a frame (the syncword).
    NotAFrame,
    /// The frame's header and scale factors fail their check.
    BadCrc,
    /// The frame is longer than the data.
    Truncated,
}

impl core::fmt::Display for SbcError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            SbcError::BadShape => "SBC frames have 4, 8, 12 or 16 blocks of 4 or 8 subbands",
            SbcError::BadBitpool => "the bitpool is outside what the channel mode and subbands allow",
            SbcError::ShortInput => "fewer samples than a frame codes",
            SbcError::ShortOutput => "no room for the frame",
            SbcError::NotAFrame => "not an SBC frame",
            SbcError::BadCrc => "the frame's header is damaged",
            SbcError::Truncated => "the frame is cut short",
        })
    }
}

/// What a stream of frames is: their frequency, channel mode, shape,
/// allocation and bitpool, which every frame's header repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub frequency: Frequency,
    pub mode: ChannelMode,
    /// 4, 8, 12 or 16.
    pub blocks: u8,
    /// 4 or 8.
    pub subbands: u8,
    pub allocation: Allocation,
    pub bitpool: u8,
}

impl Config {
    pub const fn channels(&self) -> usize {
        self.mode.channels()
    }

    /// The samples of each channel a frame codes.
    pub const fn samples(&self) -> usize {
        self.blocks as usize * self.subbands as usize
    }

    /// The largest bitpool a frame of `mode` and `subbands` may have (B.5.1),
    /// within A2DP's bound.
    pub const fn max_bitpool(mode: ChannelMode, subbands: u8) -> u8 {
        let max = match mode {
            ChannelMode::Mono | ChannelMode::DualChannel => 16 * subbands as u32,
            ChannelMode::Stereo | ChannelMode::JointStereo => 32 * subbands as u32,
        };
        if max > MAX_BITPOOL as u32 { MAX_BITPOOL } else { max as u8 }
    }

    pub fn check(&self) -> Result<(), SbcError> {
        if !matches!(self.blocks, 4 | 8 | 12 | 16) || !matches!(self.subbands, 4 | 8) {
            return Err(SbcError::BadShape);
        }
        if self.bitpool < MIN_BITPOOL || self.bitpool > Config::max_bitpool(self.mode, self.subbands) {
            return Err(SbcError::BadBitpool);
        }
        Ok(())
    }

    /// A frame's length in bytes (B.9).
    pub const fn frame_length(&self) -> usize {
        let (blocks, subbands, channels, bitpool) =
            (self.blocks as usize, self.subbands as usize, self.channels(), self.bitpool as usize);
        let fixed = 4 + (4 * subbands * channels) / 8;
        match self.mode {
            ChannelMode::Mono | ChannelMode::DualChannel => fixed + (blocks * channels * bitpool).div_ceil(8),
            ChannelMode::Stereo => fixed + (blocks * bitpool).div_ceil(8),
            ChannelMode::JointStereo => fixed + (subbands + blocks * bitpool).div_ceil(8),
        }
    }

    /// The bit rate of a stream of these frames, in bits a second.
    pub const fn bitrate(&self) -> u32 {
        (8 * self.frame_length() as u64 * self.frequency.hz() as u64 / self.samples() as u64) as u32
    }

    /// The second and third bytes of a frame's header.
    fn header(&self) -> [u8; 2] {
        let blocks = (self.blocks / 4 - 1) & 3;
        let subbands = (self.subbands == 8) as u8;
        [
            (self.frequency as u8) << 6
                | blocks << 4
                | (self.mode as u8) << 2
                | (self.allocation as u8) << 1
                | subbands,
            self.bitpool,
        ]
    }

    /// The configuration a frame's second and third header bytes say.
    #[cfg(test)]
    fn from_header(b1: u8, bitpool: u8) -> Config {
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

/// CRC-8 of the first `bits` bits of `data`, most significant first: SBC's
/// check of a frame's header and scale factors (B.6.1.1: G(X) = X^8 + X^4 +
/// X^3 + X^2 + 1, from $0F).
fn crc8(data: &[u8], bits: usize) -> u8 {
    let mut crc = 0x0Fu8;
    for i in 0..bits {
        let bit = (data[i / 8] >> (7 - i % 8)) & 1;
        let top = crc >> 7;
        crc <<= 1;
        if top ^ bit != 0 {
            crc ^= 0x1D;
        }
    }
    crc
}

/// Each subband's bits (B.6.3), from the scale factors of the frame's
/// channels: the same on both sides, so that frames need not carry it.
fn allocate(config: &Config, scale_factors: &[[u8; 8]; 2], bits: &mut [[u8; 8]; 2]) {
    let subbands = config.subbands as usize;
    let mut bitneed = [[0i32; 8]; 2];
    let channels = config.channels();
    for ch in 0..channels {
        for sb in 0..subbands {
            let sf = scale_factors[ch][sb] as i32;
            bitneed[ch][sb] = match config.allocation {
                Allocation::Snr => sf,
                Allocation::Loudness if sf == 0 => -5,
                Allocation::Loudness => {
                    let f = config.frequency as usize;
                    let offset = if subbands == 4 { tables::OFFSET4[f][sb] } else { tables::OFFSET8[f][sb] };
                    let loudness = sf - offset as i32;
                    if loudness > 0 { loudness / 2 } else { loudness }
                }
            };
        }
    }
    *bits = [[0; 8]; 2];
    match config.mode {
        // Each channel on its own, with the whole bitpool.
        ChannelMode::Mono | ChannelMode::DualChannel => {
            for ch in 0..channels {
                share(config.bitpool as i32, &[&bitneed[ch][..subbands]], &mut [&mut bits[ch][..subbands]]);
            }
        }
        // Both channels from one bitpool, the remaining bits by turns.
        ChannelMode::Stereo | ChannelMode::JointStereo => {
            let (left, right) = bits.split_at_mut(1);
            share(
                config.bitpool as i32,
                &[&bitneed[0][..subbands], &bitneed[1][..subbands]],
                &mut [&mut left[0][..subbands], &mut right[0][..subbands]],
            );
        }
    }
}

/// Shares `bitpool` bits between the subbands of one or two channels by
/// their `need`s: whole bit slices from the greatest need down while they
/// fit, then what is left one bit at a time from subband 0, alternating
/// between the channels (B.6.3.1 and B.6.3.2).
fn share(bitpool: i32, need: &[&[i32]], bits: &mut [&mut [u8]]) {
    let max_need = need.iter().flat_map(|n| n.iter()).copied().fold(0, i32::max);
    let mut bitcount = 0;
    let mut slicecount = 0;
    let mut bitslice = max_need + 1;
    // Ends: with each slice lower, every subband counts for one more bit
    // until it has its 16, and the bitpool is no more than all can have
    // (Config::check); the bound only guards against a bitpool beyond it.
    for _ in 0..64 {
        bitslice -= 1;
        bitcount += slicecount;
        slicecount = 0;
        for &n in need.iter().flat_map(|n| n.iter()) {
            if n > bitslice + 1 && n < bitslice + 16 {
                slicecount += 1;
            } else if n == bitslice + 1 {
                slicecount += 2;
            }
        }
        if bitcount + slicecount >= bitpool {
            break;
        }
    }
    if bitcount + slicecount == bitpool {
        bitcount += slicecount;
        bitslice -= 1;
    }
    for (ch_need, ch_bits) in need.iter().zip(bits.iter_mut()) {
        for (&n, b) in ch_need.iter().zip(ch_bits.iter_mut()) {
            *b = if n < bitslice + 2 { 0 } else { (n - bitslice).min(MAX_BITS as i32) as u8 };
        }
    }
    let channels = need.len();
    let subbands = need[0].len();
    // What is left: first to the subbands that have bits, or could have
    // two; then a bit to any with fewer than 16.
    let mut i = 0;
    while bitcount < bitpool && i < subbands * channels {
        let (ch, sb) = (i % channels, i / channels);
        let b = &mut bits[ch][sb];
        if (2..MAX_BITS).contains(b) {
            *b += 1;
            bitcount += 1;
        } else if need[ch][sb] == bitslice + 1 && bitpool > bitcount + 1 {
            *b = 2;
            bitcount += 2;
        }
        i += 1;
    }
    let mut i = 0;
    while bitcount < bitpool && i < subbands * channels {
        let (ch, sb) = (i % channels, i / channels);
        let b = &mut bits[ch][sb];
        if *b < MAX_BITS {
            *b += 1;
            bitcount += 1;
        }
        i += 1;
    }
}

/// Writes bits into a frame, most significant first.
struct BitWriter<'a> {
    out: &'a mut [u8],
    pos: usize,
}

impl<'a> BitWriter<'a> {
    fn new(out: &'a mut [u8]) -> BitWriter<'a> {
        BitWriter { out, pos: 0 }
    }

    /// Writes the low `n` bits of `v` (`n` up to 16).
    fn put(&mut self, v: u32, n: u32) {
        for i in (0..n).rev() {
            let bit = ((v >> i) & 1) as u8;
            let byte = &mut self.out[self.pos / 8];
            let shift = 7 - (self.pos % 8) as u32;
            *byte = (*byte & !(1 << shift)) | (bit << shift);
            self.pos += 1;
        }
    }
}

/// Reads bits from a frame, most significant first.
#[cfg(test)]
struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

#[cfg(test)]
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
