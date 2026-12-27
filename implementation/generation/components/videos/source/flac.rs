// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A small FLAC encoder (RFC 9639) for the videos' sound: 16-bit PCM in
//! blocks of [`BLOCK`] samples, each channel coded with the smallest of the
//! fixed predictors of order 0 to 4 (or verbatim, or as a constant), its
//! residual Rice-coded in the best number of partitions, and stereo as
//! left/right, left/side, side/right or mid/side, whichever is smallest.
//! Every frame carries its CRC-8 and CRC-16; STREAMINFO has the MD5 of the
//! samples.
//!
//! A decoder for the tests checks that every stream comes back exactly.

use md5::{Digest, Md5};

/// Samples per channel in a block (the last block may be shorter).
pub const BLOCK: usize = 4096;

/// The finest Rice partitioning tried (2^8 partitions).
const MAX_PARTITION_ORDER: u32 = 8;

/// The highest fixed predictor order.
const MAX_ORDER: usize = 4;

/// An encoded stream: STREAMINFO and the frames, one per block.
#[derive(Clone, Debug)]
pub struct Flac {
    pub rate: u32,
    pub channels: usize,
    /// The STREAMINFO block's body.
    pub streaminfo: [u8; 34],
    /// The frames; frame `i` starts at sample `i * BLOCK`.
    pub frames: Vec<Vec<u8>>,
}

impl Flac {
    /// The `fLaC` marker and the STREAMINFO block (flagged last): the start
    /// of a `.flac` file and Matroska's CodecPrivate for `A_FLAC`.
    pub fn header(&self) -> Vec<u8> {
        let mut out = b"fLaC".to_vec();
        out.extend_from_slice(&[0x80, 0, 0, 34]);
        out.extend_from_slice(&self.streaminfo);
        out
    }
}

/// Encodes interleaved 16-bit samples of `channels` (1 to 8) channels.
///
/// # Panics
///
/// If `channels` is not 1 to 8, or the samples do not fill whole frames of
/// them.
pub fn encode(pcm: &[i16], channels: usize, rate: u32) -> Flac {
    assert!((1..=8).contains(&channels) && pcm.len().is_multiple_of(channels), "{channels} channels");
    assert!(rate > 0 && rate < 1 << 20, "sample rate {rate}");
    let samples = pcm.len() / channels;
    let mut md5 = Md5::new();
    for s in pcm {
        md5.update(s.to_le_bytes());
    }
    let mut frames = Vec::with_capacity(samples.div_ceil(BLOCK));
    for (number, block) in pcm.chunks(BLOCK * channels).enumerate() {
        let n = block.len() / channels;
        let chans: Vec<Vec<i32>> =
            (0..channels).map(|c| (0..n).map(|i| block[i * channels + c] as i32).collect()).collect();
        frames.push(encode_frame(number as u64, &chans, rate, None));
    }
    let (min_frame, max_frame) = frames.iter().fold((u32::MAX, 0), |(lo, hi), f| {
        let len = f.len() as u32;
        (lo.min(len), hi.max(len))
    });
    let mut w = BitWriter::default();
    w.put(16, BLOCK as u64);
    w.put(16, BLOCK as u64);
    w.put(24, if frames.is_empty() { 0 } else { min_frame as u64 });
    w.put(24, max_frame as u64);
    w.put(20, rate as u64);
    w.put(3, channels as u64 - 1);
    w.put(5, 15);
    w.put(36, samples as u64);
    for b in md5.finalize() {
        w.put(8, b as u64);
    }
    let streaminfo = w.finish().try_into().expect("STREAMINFO is 34 bytes");
    Flac { rate, channels, streaminfo, frames }
}

/// How the two channels of a stereo frame are coded (the frame header's
/// channel assignment).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stereo {
    LeftRight = 1,
    LeftSide = 8,
    SideRight = 9,
    MidSide = 10,
}

/// Encodes one frame. `force` picks the stereo coding (for the tests).
fn encode_frame(number: u64, chans: &[Vec<i32>], rate: u32, force: Option<Stereo>) -> Vec<u8> {
    let n = chans[0].len();
    // The subframes, with the channel assignment.
    let (assignment, subframes) = if chans.len() == 2 {
        let (l, r) = (&chans[0], &chans[1]);
        let mid: Vec<i32> = l.iter().zip(r).map(|(a, b)| (a + b) >> 1).collect();
        let side: Vec<i32> = l.iter().zip(r).map(|(a, b)| a - b).collect();
        let (pl, pr) = (plan(l, 16), plan(r, 16));
        let (pm, ps) = (plan(&mid, 16), plan(&side, 17));
        let options = [
            (Stereo::LeftRight, pl.bits + pr.bits),
            (Stereo::LeftSide, pl.bits + ps.bits),
            (Stereo::SideRight, ps.bits + pr.bits),
            (Stereo::MidSide, pm.bits + ps.bits),
        ];
        let best = match force {
            Some(s) => s,
            None => options.iter().min_by_key(|o| o.1).map(|o| o.0).unwrap_or(Stereo::LeftRight),
        };
        let pair = match best {
            Stereo::LeftRight => [(l, pl), (r, pr)],
            Stereo::LeftSide => [(l, pl), (&side, ps)],
            Stereo::SideRight => [(&side, ps), (r, pr)],
            Stereo::MidSide => [(&mid, pm), (&side, ps)],
        };
        let subframes: Vec<(Vec<i32>, Plan)> = pair.into_iter().map(|(s, p)| (s.clone(), p)).collect();
        (best as u64, subframes)
    } else {
        (chans.len() as u64 - 1, chans.iter().map(|c| (c.clone(), plan(c, 16))).collect())
    };

    let mut w = BitWriter::default();
    // Sync code, reserved bit, fixed block size.
    w.put(15, 0b111_1111_1111_1100);
    w.put(1, 0);
    let (size_code, size_extra) = match n {
        4096 => (12, None),
        _ if n <= 256 => (6, Some((8, n as u64 - 1))),
        _ => (7, Some((16, n as u64 - 1))),
    };
    w.put(4, size_code);
    w.put(4, rate_code(rate));
    w.put(4, assignment);
    // 16 bits per sample, reserved bit.
    w.put(3, 0b100);
    w.put(1, 0);
    for b in utf8_number(number) {
        w.put(8, b as u64);
    }
    if let Some((bits, v)) = size_extra {
        w.put(bits, v);
    }
    let crc = crc8(&w.bytes);
    w.put(8, crc as u64);
    for (samples, p) in &subframes {
        write_subframe(&mut w, samples, p);
    }
    let mut bytes = w.finish();
    let crc = crc16(&bytes);
    bytes.extend_from_slice(&crc.to_be_bytes());
    bytes
}

/// The frame header's code for a sample rate (0 means "see STREAMINFO").
fn rate_code(rate: u32) -> u64 {
    match rate {
        88_200 => 1,
        176_400 => 2,
        192_000 => 3,
        8_000 => 4,
        16_000 => 5,
        22_050 => 6,
        24_000 => 7,
        32_000 => 8,
        44_100 => 9,
        48_000 => 10,
        96_000 => 11,
        _ => 0,
    }
}

/// A frame number in FLAC's UTF-8-like coding.
fn utf8_number(v: u64) -> Vec<u8> {
    if v < 0x80 {
        return vec![v as u8];
    }
    // n bytes hold 5n + 1 bits.
    let mut n = 2;
    while n < 7 && v >> (5 * n + 1) != 0 {
        n += 1;
    }
    let mut out = vec![(0xFF00u16 >> n) as u8 | (v >> (6 * (n - 1))) as u8];
    for i in (0..n - 1).rev() {
        out.push(0x80 | ((v >> (6 * i)) & 0x3F) as u8);
    }
    out
}

/// How a subframe will be coded, and its size in bits.
#[derive(Clone, Debug)]
struct Plan {
    kind: Kind,
    bits: u64,
    /// Bits per sample of this channel (17 for a side channel).
    bps: u32,
}

#[derive(Clone, Debug)]
enum Kind {
    Constant,
    Verbatim,
    Fixed { order: usize, rice: Rice },
}

/// A Rice coding of a residual.
#[derive(Clone, Debug)]
struct Rice {
    /// 5-bit parameters (method 1) instead of 4-bit ones.
    wide: bool,
    partition_order: u32,
    params: Vec<u32>,
}

/// The smallest coding of one channel's samples.
fn plan(samples: &[i32], bps: u32) -> Plan {
    let n = samples.len();
    if samples.iter().all(|&s| s == samples[0]) {
        return Plan { kind: Kind::Constant, bits: 8 + bps as u64, bps };
    }
    let mut best = Plan { kind: Kind::Verbatim, bits: 8 + n as u64 * bps as u64, bps };
    for order in 0..=MAX_ORDER.min(n - 1) {
        let residual = fixed_residual(samples, order);
        let (rice, bits) = rice_plan(&residual, n, order);
        let total = 8 + order as u64 * bps as u64 + bits;
        if total < best.bits {
            best = Plan { kind: Kind::Fixed { order, rice }, bits: total, bps };
        }
    }
    best
}

/// The residual of the fixed predictor of `order` (after the warm-up samples).
fn fixed_residual(x: &[i32], order: usize) -> Vec<i32> {
    (order..x.len())
        .map(|i| match order {
            0 => x[i],
            1 => x[i] - x[i - 1],
            2 => x[i] - 2 * x[i - 1] + x[i - 2],
            3 => x[i] - 3 * x[i - 1] + 3 * x[i - 2] - x[i - 3],
            _ => x[i] - 4 * x[i - 1] + 6 * x[i - 2] - 4 * x[i - 3] + x[i - 4],
        })
        .collect()
}

/// Folds a signed residual into an unsigned number (0, -1, 1, -2, ...).
#[inline]
fn fold(r: i32) -> u32 {
    ((r << 1) ^ (r >> 31)) as u32
}

/// The best Rice coding of a residual of a block of `n` samples after
/// `order` warm-up samples, and its size in bits (method, partition order,
/// parameters and codes).
fn rice_plan(residual: &[i32], n: usize, order: usize) -> (Rice, u64) {
    let folded: Vec<u32> = residual.iter().map(|&r| fold(r)).collect();
    let max = folded.iter().copied().max().unwrap_or(0);
    // A larger parameter than the largest value's length never helps.
    let kmax = (32 - max.leading_zeros()).min(30) as usize;
    let mut finest = 0;
    while finest < MAX_PARTITION_ORDER && n.is_multiple_of(2 << finest) && (n >> (finest + 1)) > order {
        finest += 1;
    }
    // cost[p][k]: the sum of (u >> k) over the partition's values, at the
    // finest partitioning; coarser ones add pairs of partitions together.
    let parts = 1usize << finest;
    let len = n >> finest;
    let mut cost = vec![vec![0u64; kmax + 1]; parts];
    let mut counts = vec![0u64; parts];
    let mut at = 0;
    for (p, c) in cost.iter_mut().enumerate() {
        let take = if p == 0 { len - order } else { len };
        for &u in &folded[at..at + take] {
            for (k, sum) in c.iter_mut().enumerate() {
                *sum += (u >> k) as u64;
            }
        }
        counts[p] = take as u64;
        at += take;
    }
    let mut best: Option<(Rice, u64)> = None;
    let mut level = finest;
    loop {
        for wide in [false, true] {
            let (param_bits, limit) = if wide { (5, 30) } else { (4, 14) };
            let mut bits = 2 + 4;
            let mut params = Vec::with_capacity(cost.len());
            for (c, &count) in cost.iter().zip(&counts) {
                let (k, b) = (0..=kmax.min(limit))
                    .map(|k| (k as u32, count * (k as u64 + 1) + c[k]))
                    .min_by_key(|&(_, b)| b)
                    .unwrap_or((0, count));
                bits += param_bits + b;
                params.push(k);
            }
            if best.as_ref().is_none_or(|(_, b)| bits < *b) {
                best = Some((Rice { wide, partition_order: level, params }, bits));
            }
        }
        if level == 0 {
            break;
        }
        level -= 1;
        cost = cost.chunks(2).map(|pair| pair[0].iter().zip(&pair[1]).map(|(a, b)| a + b).collect()).collect();
        counts = counts.chunks(2).map(|pair| pair[0] + pair[1]).collect();
    }
    best.expect("one partitioning at least")
}

fn write_subframe(w: &mut BitWriter, samples: &[i32], p: &Plan) {
    // Padding bit, type, no wasted bits.
    match &p.kind {
        Kind::Constant => {
            w.put(8, 0);
            w.put_signed(p.bps, samples[0]);
        }
        Kind::Verbatim => {
            w.put(8, 0b0000_0010);
            for &s in samples {
                w.put_signed(p.bps, s);
            }
        }
        Kind::Fixed { order, rice } => {
            w.put(8, (0b00_1000 | *order as u64) << 1);
            for &s in &samples[..*order] {
                w.put_signed(p.bps, s);
            }
            let residual = fixed_residual(samples, *order);
            w.put(2, rice.wide as u64);
            w.put(4, rice.partition_order as u64);
            let len = samples.len() >> rice.partition_order;
            let mut at = 0;
            for (i, &k) in rice.params.iter().enumerate() {
                let take = if i == 0 { len - order } else { len };
                w.put(if rice.wide { 5 } else { 4 }, k as u64);
                for &r in &residual[at..at + take] {
                    w.rice(k, fold(r));
                }
                at += take;
            }
        }
    }
}

/// Writes bits most significant first.
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    acc: u64,
    /// Bits waiting in `acc` (fewer than 8 between calls).
    n: u32,
}

impl BitWriter {
    /// The low `bits` (at most 56) bits of `v`.
    fn put(&mut self, bits: u32, v: u64) {
        debug_assert!(bits <= 56);
        if bits == 0 {
            return;
        }
        self.acc = (self.acc << bits) | (v & ((1u64 << bits) - 1));
        self.n += bits;
        while self.n >= 8 {
            self.n -= 8;
            self.bytes.push((self.acc >> self.n) as u8);
        }
    }

    /// A two's complement number in `bits` bits.
    fn put_signed(&mut self, bits: u32, v: i32) {
        self.put(bits, v as i64 as u64);
    }

    /// `u >> k` zeros, a one, then the low `k` bits of `u`.
    fn rice(&mut self, k: u32, u: u32) {
        let mut q = u >> k;
        while q >= 32 {
            self.put(32, 0);
            q -= 32;
        }
        self.put(q + 1, 1);
        self.put(k, u as u64);
    }

    /// Pads to a whole byte with zeros.
    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.put(8 - self.n, 0);
        }
        self.bytes
    }
}

/// CRC-8 of frame headers: polynomial x^8 + x^2 + x + 1, starting at 0.
fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
        }
    }
    crc
}

/// CRC-16 of frames: polynomial x^16 + x^15 + x^2 + 1, starting at 0.
fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x8005 } else { crc << 1 };
        }
    }
    crc
}

#[cfg(test)]
#[path = "../../../../../verification/unit/generation/components/videos/flac/decode.rs"]
pub mod decode;

#[cfg(test)]
#[path = "../../../../../verification/unit/generation/components/videos/flac/tests.rs"]
mod tests;
