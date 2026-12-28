// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A FLAC decoder for the tests: STREAMINFO and frames with constant,
//! verbatim and fixed subframes (escaped partitions and wasted bits
//! included), every CRC checked.

use super::{crc8, crc16};

/// A decoded stream.
#[derive(Debug)]
pub struct Decoded {
    pub rate: u32,
    pub channels: usize,
    pub bits: u32,
    pub min_block: u32,
    pub max_block: u32,
    pub min_frame: u32,
    pub max_frame: u32,
    pub total: u64,
    pub md5: [u8; 16],
    /// Interleaved samples.
    pub pcm: Vec<i16>,
    /// Each frame's channel assignment.
    pub assignments: Vec<u32>,
}

struct Reader<'a> {
    data: &'a [u8],
    /// Position in bits.
    pos: usize,
}

impl Reader<'_> {
    fn bit(&mut self) -> Result<u64, String> {
        let byte = *self.data.get(self.pos / 8).ok_or("the stream ends early")?;
        let b = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Ok(b as u64)
    }

    fn get(&mut self, bits: u32) -> Result<u64, String> {
        let mut v = 0;
        for _ in 0..bits {
            v = (v << 1) | self.bit()?;
        }
        Ok(v)
    }

    fn signed(&mut self, bits: u32) -> Result<i64, String> {
        if bits == 0 {
            return Ok(0);
        }
        let v = self.get(bits)?;
        Ok(((v << (64 - bits)) as i64) >> (64 - bits))
    }

    fn unary(&mut self) -> Result<u64, String> {
        let mut q = 0;
        while self.bit()? == 0 {
            q += 1;
        }
        Ok(q)
    }

    fn align(&mut self) {
        self.pos = self.pos.div_ceil(8) * 8;
    }
}

/// Decodes a whole `.flac` file.
pub fn decode(data: &[u8]) -> Result<Decoded, String> {
    if !data.starts_with(b"fLaC") {
        return Err("no fLaC marker".into());
    }
    let mut r = Reader { data, pos: 32 };
    let mut info = None;
    loop {
        let last = r.get(1)? == 1;
        let kind = r.get(7)?;
        let len = r.get(24)? as usize;
        let start = r.pos;
        if kind == 0 {
            let block = (r.get(16)? as u32, r.get(16)? as u32);
            let frame = (r.get(24)? as u32, r.get(24)? as u32);
            let rate = r.get(20)? as u32;
            let channels = r.get(3)? as usize + 1;
            let bits = r.get(5)? as u32 + 1;
            let total = r.get(36)?;
            let mut md5 = [0; 16];
            for b in &mut md5 {
                *b = r.get(8)? as u8;
            }
            info = Some((block, frame, rate, channels, bits, total, md5));
        }
        r.pos = start + len * 8;
        if last {
            break;
        }
    }
    let ((min_block, max_block), (min_frame, max_frame), rate, channels, bits, total, md5) =
        info.ok_or("no STREAMINFO")?;
    let mut pcm = Vec::new();
    let mut assignments = Vec::new();
    let mut number = 0;
    while r.pos / 8 < data.len() {
        let start = r.pos / 8;
        if r.get(15)? != 0x7FFC || r.get(1)? != 0 {
            return Err(format!("no frame at byte {start}"));
        }
        let size_code = r.get(4)?;
        let rate_code = r.get(4)?;
        let assignment = r.get(4)? as u32;
        let size_bits = r.get(3)?;
        if r.get(1)? != 0 || size_bits != 0b100 || rate_code != super::rate_code(rate) {
            return Err(format!("frame {number}: an unexpected header"));
        }
        // The frame number.
        let first = r.get(8)?;
        let extra = (!(first as u8)).leading_zeros().saturating_sub(1);
        let mut n = first & (0x7F >> extra);
        for _ in 0..extra {
            n = (n << 6) | (r.get(8)? & 0x3F);
        }
        if n != number {
            return Err(format!("frame {number} is numbered {n}"));
        }
        let block = match size_code {
            12 => 4096,
            6 => r.get(8)? as usize + 1,
            7 => r.get(16)? as usize + 1,
            c => return Err(format!("block size code {c}")),
        };
        let crc = crc8(&data[start..r.pos / 8]);
        if r.get(8)? as u8 != crc {
            return Err(format!("frame {number}: a bad header CRC"));
        }
        let mut chans = Vec::new();
        for c in 0..channels {
            let side = matches!((assignment, c), (8, 1) | (9, 0) | (10, 1));
            chans.push(subframe(&mut r, block, bits + side as u32)?);
        }
        r.align();
        let crc = crc16(&data[start..r.pos / 8]);
        if r.get(16)? as u16 != crc {
            return Err(format!("frame {number}: a bad CRC"));
        }
        if channels == 2 {
            let (a, b) = (chans[0].clone(), chans[1].clone());
            let (l, rr): (Vec<i64>, Vec<i64>) = match assignment {
                1 => (a, b),
                8 => (a.clone(), a.iter().zip(&b).map(|(l, s)| l - s).collect()),
                9 => (a.iter().zip(&b).map(|(s, r)| s + r).collect(), b),
                10 => a
                    .iter()
                    .zip(&b)
                    .map(|(&m, &s)| {
                        let m = (m << 1) | (s & 1);
                        ((m + s) >> 1, (m - s) >> 1)
                    })
                    .unzip(),
                x => return Err(format!("channel assignment {x}")),
            };
            chans = vec![l, rr];
        } else if assignment as usize != channels - 1 {
            return Err(format!("channel assignment {assignment}"));
        }
        for i in 0..block {
            for ch in &chans {
                pcm.push(i16::try_from(ch[i]).map_err(|_| "a sample out of range")?);
            }
        }
        assignments.push(assignment);
        number += 1;
    }
    Ok(Decoded { rate, channels, bits, min_block, max_block, min_frame, max_frame, total, md5, pcm, assignments })
}

fn subframe(r: &mut Reader<'_>, n: usize, bps: u32) -> Result<Vec<i64>, String> {
    if r.get(1)? != 0 {
        return Err("a subframe's padding bit is set".into());
    }
    let kind = r.get(6)?;
    let wasted = if r.get(1)? == 1 { r.unary()? as u32 + 1 } else { 0 };
    let bps = bps - wasted;
    let mut x: Vec<i64> = match kind {
        0 => vec![r.signed(bps)?; n],
        1 => (0..n).map(|_| r.signed(bps)).collect::<Result<_, _>>()?,
        8..=12 => {
            let order = (kind - 8) as usize;
            let mut x: Vec<i64> = (0..order).map(|_| r.signed(bps)).collect::<Result<_, _>>()?;
            let res = residual(r, n, order)?;
            for e in res {
                let i = x.len();
                let p = match order {
                    0 => 0,
                    1 => x[i - 1],
                    2 => 2 * x[i - 1] - x[i - 2],
                    3 => 3 * x[i - 1] - 3 * x[i - 2] + x[i - 3],
                    _ => 4 * x[i - 1] - 6 * x[i - 2] + 4 * x[i - 3] - x[i - 4],
                };
                x.push(p + e);
            }
            x
        }
        k => return Err(format!("subframe type {k} is not supported here")),
    };
    for v in &mut x {
        *v <<= wasted;
    }
    Ok(x)
}

fn residual(r: &mut Reader<'_>, n: usize, order: usize) -> Result<Vec<i64>, String> {
    let method = r.get(2)?;
    let param_bits = match method {
        0 => 4,
        1 => 5,
        m => return Err(format!("residual coding method {m}")),
    };
    let partition_order = r.get(4)?;
    let parts = 1usize << partition_order;
    if !n.is_multiple_of(parts) || n / parts < order {
        return Err("a bad partition order".into());
    }
    let mut out = Vec::with_capacity(n - order);
    for p in 0..parts {
        let count = if p == 0 { n / parts - order } else { n / parts };
        let k = r.get(param_bits)? as u32;
        if k == (1 << param_bits) - 1 {
            let raw = r.get(5)? as u32;
            for _ in 0..count {
                out.push(r.signed(raw)?);
            }
        } else {
            for _ in 0..count {
                let u = (r.unary()? << k) | r.get(k)?;
                out.push(((u >> 1) as i64) ^ -((u & 1) as i64));
            }
        }
    }
    Ok(out)
}
