// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A2DP, the advanced audio distribution profile (A2DP 1.4.1), as an audio
//! source: SBC's codec information ([`SbcCapabilities`],
//! [`SbcConfiguration`]), the signalling of a stream to a sink
//! ([`Source`]), and the media packets that carry its frames
//! ([`MediaPackets`]).

mod source;
#[cfg(test)]
#[path = "../../../../../verification/unit/libraries/bluetooth/a2dp/tests.rs"]
mod tests;

use alloc::vec::Vec;

pub use source::{Event, Failure, Source, State, Stream};

use crate::sbc::{Allocation, ChannelMode, Config, Frequency};

/// A2DP's error codes (5.1.3), beside AVDTP's.
pub mod error {
    pub const INVALID_CODEC_TYPE: u8 = 0xC1;
    pub const NOT_SUPPORTED_CODEC_TYPE: u8 = 0xC2;
    pub const INVALID_SAMPLING_FREQUENCY: u8 = 0xC3;
    pub const INVALID_CHANNEL_MODE: u8 = 0xC5;
    pub const INVALID_SUBBANDS: u8 = 0xC7;
    pub const INVALID_ALLOCATION_METHOD: u8 = 0xC9;
    pub const INVALID_MINIMUM_BITPOOL_VALUE: u8 = 0xCB;
    pub const INVALID_MAXIMUM_BITPOOL_VALUE: u8 = 0xCD;
    pub const INVALID_BLOCK_LENGTH: u8 = 0xDD;
    pub const INVALID_CP_TYPE: u8 = 0xE0;
}

/// The local stream endpoint's identifier: this computer has one, an SBC
/// audio source.
pub const LOCAL_SEID: u8 = 1;

/// SBC's codec information elements (4.3.2): each field's bits are the
/// values supported (in a capability) or the one chosen (in a
/// configuration).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SbcCapabilities {
    /// 16, 32, 44.1 and 48 kHz: bits 3 to 0.
    pub frequencies: u8,
    /// Mono, dual channel, stereo and joint stereo: bits 3 to 0.
    pub modes: u8,
    /// 4, 8, 12 and 16 blocks: bits 3 to 0.
    pub blocks: u8,
    /// 4 and 8 subbands: bits 1 and 0.
    pub subbands: u8,
    /// SNR and loudness: bits 1 and 0.
    pub allocations: u8,
    pub min_bitpool: u8,
    pub max_bitpool: u8,
}

/// The bitpool this source sends at most: A2DP's high quality (Table 4.7).
pub const MAX_BITPOOL: u8 = 53;

impl SbcCapabilities {
    /// What this source encodes: every frequency, mode, shape and
    /// allocation, up to A2DP's high quality.
    pub const fn ours() -> SbcCapabilities {
        SbcCapabilities {
            frequencies: 0xF,
            modes: 0xF,
            blocks: 0xF,
            subbands: 0x3,
            allocations: 0x3,
            min_bitpool: crate::sbc::MIN_BITPOOL,
            max_bitpool: MAX_BITPOOL,
        }
    }

    pub fn parse(info: &[u8]) -> Option<SbcCapabilities> {
        let &[a, b, min, max] = info.get(..4)? else { return None };
        Some(SbcCapabilities {
            frequencies: a >> 4,
            modes: a & 0xF,
            blocks: b >> 4,
            subbands: (b >> 2) & 3,
            allocations: b & 3,
            min_bitpool: min,
            max_bitpool: max,
        })
    }

    pub fn encode(&self) -> [u8; 4] {
        [
            self.frequencies << 4 | self.modes,
            self.blocks << 4 | self.subbands << 2 | self.allocations,
            self.min_bitpool,
            self.max_bitpool,
        ]
    }
}

/// A stream's SBC configuration: one value of each field, and the range of
/// bitpools the sink takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SbcConfiguration {
    pub frequency: Frequency,
    pub mode: ChannelMode,
    pub blocks: u8,
    pub subbands: u8,
    pub allocation: Allocation,
    pub min_bitpool: u8,
    pub max_bitpool: u8,
}

/// The single field value of `bits` (the most significant bit is the
/// first value of `values`), `None` unless exactly one is set.
fn one<T: Copy>(bits: u8, values: &[T]) -> Option<T> {
    (bits.count_ones() == 1).then(|| values[values.len() - 1 - bits.trailing_zeros() as usize])
}

/// The first of `preference` whose bit is set in `bits`.
fn first<T: Copy + PartialEq>(bits: u8, values: &[T], preference: &[T]) -> Option<T> {
    preference.iter().copied().find(|p| {
        let i = values.iter().position(|v| v == p).expect("a preference is a value");
        bits & (1 << (values.len() - 1 - i)) != 0
    })
}

/// The bit of `value` in a field of `values` (the first the most
/// significant).
fn bit_of<T: PartialEq>(value: T, values: &[T]) -> u8 {
    let i = values.iter().position(|v| *v == value).expect("a value of the field");
    1 << (values.len() - 1 - i)
}

const FREQUENCIES: [Frequency; 4] = [Frequency::Hz16000, Frequency::Hz32000, Frequency::Hz44100, Frequency::Hz48000];
const MODES: [ChannelMode; 4] =
    [ChannelMode::Mono, ChannelMode::DualChannel, ChannelMode::Stereo, ChannelMode::JointStereo];
const BLOCKS: [u8; 4] = [4, 8, 12, 16];
const SUBBANDS: [u8; 2] = [4, 8];
const ALLOCATIONS: [Allocation; 2] = [Allocation::Snr, Allocation::Loudness];

impl SbcConfiguration {
    /// The configuration to ask a sink of `sink`'s capabilities for: 48
    /// kHz (the computer's sound's own rate) or else 44.1, joint stereo,
    /// sixteen blocks of eight subbands, loudness, and bitpools up to A2DP's
    /// high quality. `None` if the sink takes nothing this source sends.
    pub fn choose(sink: &SbcCapabilities) -> Option<SbcConfiguration> {
        use ChannelMode::*;
        use Frequency::*;
        let frequency = first(sink.frequencies, &FREQUENCIES, &[Hz48000, Hz44100, Hz32000, Hz16000])?;
        let mode = first(sink.modes, &MODES, &[JointStereo, Stereo, DualChannel, Mono])?;
        let blocks = first(sink.blocks, &BLOCKS, &[16, 12, 8, 4])?;
        let subbands = first(sink.subbands, &SUBBANDS, &[8, 4])?;
        let allocation = first(sink.allocations, &ALLOCATIONS, &[Allocation::Loudness, Allocation::Snr])?;
        let most = Config::max_bitpool(mode, subbands);
        let min_bitpool = sink.min_bitpool.max(crate::sbc::MIN_BITPOOL);
        let max_bitpool = sink.max_bitpool.min(most);
        if min_bitpool > max_bitpool {
            return None;
        }
        Some(SbcConfiguration {
            frequency,
            mode,
            blocks,
            subbands,
            allocation,
            min_bitpool,
            max_bitpool: max_bitpool.min(MAX_BITPOOL.max(min_bitpool)),
        })
    }

    /// The configuration a sink asks for in a set or reconfiguration:
    /// exactly one value of each field (this source sends any), and a
    /// bitpool range it can send in. Else the A2DP error to reject it with.
    pub fn from_info(info: &[u8]) -> Result<SbcConfiguration, u8> {
        let c = SbcCapabilities::parse(info).ok_or(crate::avdtp::error::BAD_PAYLOAD_FORMAT)?;
        let frequency = one(c.frequencies, &FREQUENCIES).ok_or(error::INVALID_SAMPLING_FREQUENCY)?;
        let mode = one(c.modes, &MODES).ok_or(error::INVALID_CHANNEL_MODE)?;
        let blocks = one(c.blocks, &BLOCKS).ok_or(error::INVALID_BLOCK_LENGTH)?;
        let subbands = one(c.subbands, &SUBBANDS).ok_or(error::INVALID_SUBBANDS)?;
        let allocation = one(c.allocations, &ALLOCATIONS).ok_or(error::INVALID_ALLOCATION_METHOD)?;
        let most = Config::max_bitpool(mode, subbands);
        if !(crate::sbc::MIN_BITPOOL..=most).contains(&c.min_bitpool) {
            return Err(error::INVALID_MINIMUM_BITPOOL_VALUE);
        }
        if c.max_bitpool < c.min_bitpool || c.max_bitpool > crate::sbc::MAX_BITPOOL {
            return Err(error::INVALID_MAXIMUM_BITPOOL_VALUE);
        }
        Ok(SbcConfiguration {
            frequency,
            mode,
            blocks,
            subbands,
            allocation,
            min_bitpool: c.min_bitpool,
            max_bitpool: c.max_bitpool.min(most),
        })
    }

    pub fn encode(&self) -> [u8; 4] {
        SbcCapabilities {
            frequencies: bit_of(self.frequency, &FREQUENCIES),
            modes: bit_of(self.mode, &MODES),
            blocks: bit_of(self.blocks, &BLOCKS),
            subbands: bit_of(self.subbands, &SUBBANDS),
            allocations: bit_of(self.allocation, &ALLOCATIONS),
            min_bitpool: self.min_bitpool,
            max_bitpool: self.max_bitpool,
        }
        .encode()
    }

    /// The bitpool to send at first: A2DP's high quality for the frequency
    /// and mode (Table 4.7), within the sink's range.
    pub fn bitpool(&self) -> u8 {
        let high = match (self.mode.channels(), self.frequency) {
            (1, Frequency::Hz48000) => 29,
            (1, _) => 31,
            _ if matches!(self.mode, ChannelMode::DualChannel) && self.frequency == Frequency::Hz48000 => 29,
            _ if matches!(self.mode, ChannelMode::DualChannel) => 31,
            (_, Frequency::Hz48000) => 51,
            _ => 53,
        };
        high.clamp(self.min_bitpool, self.max_bitpool)
    }

    /// The SBC frames of this configuration at `bitpool`.
    pub fn config(&self, bitpool: u8) -> Config {
        Config {
            frequency: self.frequency,
            mode: self.mode,
            blocks: self.blocks,
            subbands: self.subbands,
            allocation: self.allocation,
            bitpool: bitpool.clamp(self.min_bitpool, self.max_bitpool),
        }
    }
}

/// The RTP header of media packets (AVDTP's basic service), and SBC's
/// payload header (4.3.4): whole frames, up to fifteen in a packet.
pub struct MediaPackets {
    mtu: usize,
    sequence: u16,
    /// The first sample of the next packet, at the stream's rate.
    timestamp: u32,
}

/// RTP's version 2 without padding, extension or CSRCs, and the dynamic
/// payload type (96) A2DP's SBC takes; the stream's synchronisation source.
const RTP_FIRST: u8 = 0x80;
const PAYLOAD_TYPE: u8 = 96;
const SSRC: u32 = 1;
/// The headers' length: RTP's, then SBC's.
pub const HEADERS: usize = 12 + 1;
/// The most frames a packet's header can count.
pub const MAX_FRAMES: usize = 15;

impl MediaPackets {
    /// Packets for a transport channel that carries SDUs of `mtu` bytes.
    pub fn new(mtu: u16) -> MediaPackets {
        MediaPackets { mtu: mtu as usize, sequence: 1, timestamp: 0 }
    }

    /// How many frames of `frame_length` bytes fit a packet (0 if not one).
    pub fn frames_per_packet(&self, frame_length: usize) -> usize {
        (self.mtu.saturating_sub(HEADERS) / frame_length.max(1)).min(MAX_FRAMES)
    }

    /// A packet of `count` whole frames, `frames` their bytes, each of
    /// `samples` samples a channel.
    pub fn packet(&mut self, frames: &[u8], count: usize, samples: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADERS + frames.len());
        out.extend_from_slice(&[RTP_FIRST, PAYLOAD_TYPE]);
        out.extend_from_slice(&self.sequence.to_be_bytes());
        out.extend_from_slice(&self.timestamp.to_be_bytes());
        out.extend_from_slice(&SSRC.to_be_bytes());
        out.push(count.min(MAX_FRAMES) as u8);
        out.extend_from_slice(frames);
        self.sequence = self.sequence.wrapping_add(1);
        self.skip(count * samples);
        out
    }

    /// Moves the timestamp on by `samples` that are not sent (a pause).
    pub fn skip(&mut self, samples: usize) {
        self.timestamp = self.timestamp.wrapping_add(samples as u32);
    }
}
