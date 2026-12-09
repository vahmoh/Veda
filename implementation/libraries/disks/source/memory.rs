// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Disks in memory, for tests: what was written to them, and a write
//! that fails when a test wants one to, as a disk does when the power goes.
//!
//! [`Memory`] is a small disk kept whole, with every write in order;
//! [`Sparse`] is a disk of any size that keeps only what was written to it,
//! and where: an installation's tests ask it which sectors were touched.

use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;

use crate::{DiskError, Sectors, Span};

/// A disk in memory.
#[derive(Clone)]
pub struct Memory {
    sector_size: u32,
    pub bytes: Vec<u8>,
    /// The first sector and the sector count of every write, in order.
    pub writes: Vec<(u64, u64)>,
    pub flushes: usize,
    /// How many more writes succeed: the one after fails, and every one
    /// after it (`None`: all succeed).
    pub writes_left: Option<usize>,
}

impl Memory {
    /// A disk of `sectors` sectors of `sector_size` bytes, all zero.
    pub fn new(sector_size: u32, sectors: u64) -> Memory {
        Memory {
            sector_size,
            bytes: vec![0; (sectors * sector_size as u64) as usize],
            writes: Vec::new(),
            flushes: 0,
            writes_left: None,
        }
    }

    /// The bytes of `count` sectors from sector `lba` on.
    pub fn at(&self, lba: u64, count: u64) -> &[u8] {
        let size = self.sector_size as usize;
        &self.bytes[lba as usize * size..(lba + count) as usize * size]
    }

    fn range(&self, lba: u64, len: usize) -> Result<core::ops::Range<usize>, DiskError> {
        let size = self.sector_size as usize;
        if !len.is_multiple_of(size) {
            return Err(DiskError::OutOfRange);
        }
        let start = (lba as usize).checked_mul(size).ok_or(DiskError::OutOfRange)?;
        let end = start.checked_add(len).filter(|&end| end <= self.bytes.len()).ok_or(DiskError::OutOfRange)?;
        Ok(start..end)
    }
}

impl Sectors for Memory {
    fn sector_size(&self) -> u32 {
        self.sector_size
    }

    fn sectors(&self) -> u64 {
        self.bytes.len() as u64 / self.sector_size as u64
    }

    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), DiskError> {
        let range = self.range(lba, buf.len())?;
        buf.copy_from_slice(&self.bytes[range]);
        Ok(())
    }

    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), DiskError> {
        let range = self.range(lba, data.len())?;
        match &mut self.writes_left {
            Some(0) => return Err(DiskError::Io),
            Some(left) => *left -= 1,
            None => {}
        }
        self.bytes[range].copy_from_slice(data);
        self.writes.push((lba, data.len() as u64 / self.sector_size as u64));
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        self.flushes += 1;
        Ok(())
    }
}

/// The bytes a [`Sparse`] disk keeps together.
const CHUNK: usize = 64 * 1024;

/// A disk of any size in memory, which keeps only the parts written to:
/// the rest reads as zeros.
#[derive(Clone)]
pub struct Sparse {
    sector_size: u32,
    sectors: u64,
    chunks: BTreeMap<u64, Vec<u8>>,
    written: Vec<Span>,
    pub flushes: usize,
    /// How many more writes succeed: the one after fails, and every one
    /// after it (`None`: all succeed).
    pub writes_left: Option<usize>,
    /// How many writes fail once `writes_left` is used up, after which
    /// they succeed again: a disk that refuses for a moment (`None`: it
    /// refuses from then on).
    pub refusals: Option<usize>,
    /// How many writes succeeded.
    pub writes: usize,
}

impl Sparse {
    /// A disk of `sectors` sectors of `sector_size` bytes, all zero.
    pub fn new(sector_size: u32, sectors: u64) -> Sparse {
        Sparse {
            sector_size,
            sectors,
            chunks: BTreeMap::new(),
            written: Vec::new(),
            flushes: 0,
            writes_left: None,
            refusals: None,
            writes: 0,
        }
    }

    /// The sectors written since the disk was made or [`Sparse::forget`]
    /// was last called, as the fewest spans, in order.
    pub fn written(&self) -> Vec<Span> {
        let mut spans = self.written.clone();
        spans.sort_by_key(|s| s.first);
        let mut out: Vec<Span> = Vec::new();
        for span in spans {
            match out.last_mut() {
                Some(last) if span.first <= last.last + 1 => last.last = last.last.max(span.last),
                _ => out.push(span),
            }
        }
        out
    }

    /// Forgets which sectors were written (not what they hold).
    pub fn forget(&mut self) {
        self.written.clear();
    }

    /// Whether `span` holds the same bytes here as on `other`: only what
    /// either was written to is compared, as the rest is zeros on both.
    pub fn same(&mut self, other: &mut Sparse, span: Span) -> bool {
        let size = u64::from(self.sector_size);
        let per_chunk = CHUNK as u64 / size;
        let chunks = (span.first / per_chunk)..=(span.last / per_chunk);
        let mut kept: Vec<u64> = self.chunks.range(chunks.clone()).map(|(&i, _)| i).collect();
        kept.extend(other.chunks.range(chunks).map(|(&i, _)| i));
        kept.sort_unstable();
        kept.dedup();
        let (mut a, mut b) = (vec![0; CHUNK], vec![0; CHUNK]);
        kept.into_iter().all(|chunk| {
            // The part of the chunk that is in the span.
            let first = (chunk * per_chunk).max(span.first);
            let last = ((chunk + 1) * per_chunk - 1).min(span.last);
            let len = ((last - first + 1) * size) as usize;
            self.read(first, &mut a[..len]).is_ok() && other.read(first, &mut b[..len]).is_ok() && a[..len] == b[..len]
        })
    }

    /// The byte sector `lba` starts at, if `len` bytes from there on are
    /// whole sectors of the disk.
    fn range(&self, lba: u64, len: usize) -> Result<u64, DiskError> {
        let size = self.sector_size as u64;
        let whole = (len as u64).is_multiple_of(size);
        if !whole || lba.checked_add(len as u64 / size).is_none_or(|end| end > self.sectors) {
            return Err(DiskError::OutOfRange);
        }
        lba.checked_mul(size).ok_or(DiskError::OutOfRange)
    }
}

impl Sectors for Sparse {
    fn sector_size(&self) -> u32 {
        self.sector_size
    }

    fn sectors(&self) -> u64 {
        self.sectors
    }

    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), DiskError> {
        let mut at = self.range(lba, buf.len())?;
        let mut buf = buf;
        while !buf.is_empty() {
            let within = (at % CHUNK as u64) as usize;
            let (now, rest) = buf.split_at_mut((CHUNK - within).min(buf.len()));
            match self.chunks.get(&(at / CHUNK as u64)) {
                Some(chunk) => now.copy_from_slice(&chunk[within..within + now.len()]),
                None => now.fill(0),
            }
            at += now.len() as u64;
            buf = rest;
        }
        Ok(())
    }

    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), DiskError> {
        let mut at = self.range(lba, data.len())?;
        match &mut self.writes_left {
            Some(0) => {
                match &mut self.refusals {
                    Some(0 | 1) => (self.writes_left, self.refusals) = (None, None),
                    Some(more) => *more -= 1,
                    None => {}
                }
                return Err(DiskError::Io);
            }
            Some(left) => *left -= 1,
            None => {}
        }
        if data.is_empty() {
            return Ok(());
        }
        let mut data = data;
        let count = data.len() as u64 / self.sector_size as u64;
        while !data.is_empty() {
            let within = (at % CHUNK as u64) as usize;
            let (now, rest) = data.split_at((CHUNK - within).min(data.len()));
            let chunk = self.chunks.entry(at / CHUNK as u64).or_insert_with(|| vec![0; CHUNK]);
            chunk[within..within + now.len()].copy_from_slice(now);
            at += now.len() as u64;
            data = rest;
        }
        let span = Span { first: lba, last: lba + count - 1 };
        match self.written.last_mut() {
            Some(last) if span.first == last.last + 1 => last.last = span.last,
            _ => self.written.push(span),
        }
        self.writes += 1;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        self.flushes += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sparse_disk_keeps_what_was_written_and_where() {
        // A disk of a terabyte, of which a few sectors are written.
        let mut disk = Sparse::new(512, 1 << 31);
        let mut sector = [0u8; 1024];
        disk.read(1 << 30, &mut sector).unwrap();
        assert!(sector.iter().all(|&b| b == 0));
        // A write across two of the pieces it keeps.
        let at = (CHUNK as u64 / 512) * 7 - 1;
        disk.write(at, &[0xA5; 1024]).unwrap();
        disk.write(at + 2, &[0x5A; 512]).unwrap();
        disk.write(5, &[1; 512]).unwrap();
        disk.read(at, &mut sector).unwrap();
        assert!(sector.iter().all(|&b| b == 0xA5));
        assert_eq!(disk.written(), [Span { first: 5, last: 5 }, Span { first: at, last: at + 2 }]);
        assert_eq!(disk.writes, 3);

        // Past its end, and in parts of sectors, nothing is read or written.
        assert_eq!(disk.write((1 << 31) - 1, &[0; 1024]), Err(DiskError::OutOfRange));
        assert_eq!(disk.read(1 << 31, &mut sector), Err(DiskError::OutOfRange));
        assert_eq!(disk.write(0, &[0; 100]), Err(DiskError::OutOfRange));

        // The power goes: no write after it arrives.
        let mut before = disk.clone();
        disk.writes_left = Some(1);
        disk.write(9, &[2; 512]).unwrap();
        assert_eq!(disk.write(10, &[3; 512]), Err(DiskError::Io));
        assert!(disk.same(&mut before, Span { first: 10, last: 4096 }));
        assert!(!disk.same(&mut before, Span { first: 0, last: 9 }));
    }
}
