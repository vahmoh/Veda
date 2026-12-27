// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The home disk as its driver gives it ([`Disk`]), and the two slots on it
//! in which versions of Veda up to 0.2 kept the home ([`Old`]).
//!
//! Each slot is a header sector followed by a snapshot
//! ([`crate::snapshot`]). A save wrote the slot that did not hold the
//! newest, its records first and its header last. So the newest is read
//! whose records are whole and match its checksum, else the other. Nothing
//! writes the slots any more.

use alloc::vec::Vec;
use core::fmt;
use core::ops::Range;

use proto::fs::FsError;

use crate::snapshot::{self, ReadError, Records, Source};

/// What a header begins with.
pub(crate) const MAGIC: [u8; 8] = *b"VHOMEFS1";
/// The size of the disk's sectors.
pub const SECTOR: usize = 512;
/// The first sector of the first slot.
const SLOT0: u64 = 8;
/// The fewest sectors a disk may have.
pub const MIN_SECTORS: u64 = 2 * (SLOT0 + 64);
/// Bytes read at a time.
const TRANSFER: usize = proto::block::MAX_BUFFERED as usize;
/// Sectors in a block of a home of today.
const BLOCK: u64 = (crate::home::BLOCK / SECTOR) as u64;

/// A home's disk, in sectors of [`SECTOR`] bytes.
pub trait Disk {
    /// Reads `count` sectors (at most a transfer's worth) from `lba`: all
    /// of them, or an error.
    fn read(&self, lba: u64, count: usize) -> Result<Vec<u8>, FsError>;
    /// Writes `data`, whole sectors (at most a transfer's worth), at `lba`.
    fn write(&self, lba: u64, data: Vec<u8>) -> Result<(), FsError>;
    /// Makes what was written durable.
    fn flush(&self) -> Result<(), FsError>;
}

/// Why the home in a slot is not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ignored {
    /// The disk failed to give its header or its records.
    Unread,
    /// Its header or its records are not what was written.
    Damaged,
    /// Its records could not be followed to the end.
    Unrestored(ReadError),
}

impl fmt::Display for Ignored {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ignored::Unread => f.write_str("could not be read from the disk"),
            Ignored::Damaged => f.write_str("is damaged"),
            Ignored::Unrestored(error) => write!(f, "cannot be restored ({error})"),
        }
    }
}

/// A home in one of the slots, as its header tells of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Old {
    pub slot: u64,
    /// The sector of its header.
    start: u64,
    /// The bytes of its records, and their checksum.
    len: u64,
    crc: u32,
    generation: u64,
}

/// The homes in a disk's slots, the newest first, and the slots that may
/// have one of which their header does not tell.
pub fn find(disk: &dyn Disk, sectors: u64) -> (Vec<Old>, Vec<(u64, Ignored)>) {
    let (mut found, mut ignored) = (Vec::new(), Vec::new());
    for (slot, start) in [(0, SLOT0), (1, sectors / 2)] {
        match Old::at(disk, slot, start, sectors) {
            Ok(old) => found.extend(old),
            Err(why) => ignored.push((slot, why)),
        }
    }
    found.sort_by_key(|old| core::cmp::Reverse(old.generation));
    (found, ignored)
}

impl Old {
    /// The home in a slot, if it has one.
    fn at(disk: &dyn Disk, slot: u64, start: u64, sectors: u64) -> Result<Option<Old>, Ignored> {
        let header = disk.read(start, 1).ok().filter(|header| header.len() == SECTOR).ok_or(Ignored::Unread)?;
        if header[..8] != MAGIC {
            return Ok(None);
        }
        let word = |at: usize| u64::from_le_bytes(header[at..at + 8].try_into().unwrap_or_default());
        let (generation, len) = (word(8), word(16));
        // A snapshot fitted in its slot, and its generation had one after it.
        if len > (sectors / 2 - SLOT0 - 1) * SECTOR as u64 || generation == u64::MAX {
            return Err(Ignored::Damaged);
        }
        let crc = u32::from_le_bytes(header[24..28].try_into().unwrap_or_default());
        Ok(Some(Old { slot, start, len, crc, generation }))
    }

    /// The blocks it is in, its header among them.
    pub fn blocks(&self) -> Range<u64> {
        let end = self.start + 1 + self.len.div_ceil(SECTOR as u64);
        self.start / BLOCK..end.div_ceil(BLOCK)
    }

    /// Reads it, and hands its records to `to`. What it handed over counts
    /// only if this comes to its end.
    pub fn read(&self, disk: &dyn Disk, to: &mut dyn Records) -> Result<(), Ignored> {
        let hasher = crc32fast::Hasher::new();
        let mut src =
            DiskSource { disk, lba: self.start + 1, left: self.len, buf: Vec::new(), pos: 0, hasher, failed: false };
        match snapshot::read(&mut src, self.len, to) {
            Ok(()) if src.hasher.finalize() == self.crc => Ok(()),
            // What the disk did not give says nothing of what it holds.
            _ if src.failed => Err(Ignored::Unread),
            Ok(()) => Err(Ignored::Damaged),
            Err(error) => Err(Ignored::Unrestored(error)),
        }
    }
}

/// A snapshot's bytes read from the disk a transfer at a time, and their
/// checksum.
struct DiskSource<'a> {
    disk: &'a dyn Disk,
    /// The next sector to read, and the snapshot's bytes still on the disk.
    lba: u64,
    left: u64,
    buf: Vec<u8>,
    pos: usize,
    hasher: crc32fast::Hasher,
    /// The disk failed a read.
    failed: bool,
}

impl Source for DiskSource<'_> {
    fn read(&mut self, out: &mut [u8]) -> bool {
        let mut done = 0;
        while done < out.len() {
            if self.pos == self.buf.len() {
                if self.left == 0 {
                    return false;
                }
                let bytes = self.left.min(TRANSFER as u64) as usize;
                let sectors = bytes.div_ceil(SECTOR);
                let read = self.disk.read(self.lba, sectors).ok().filter(|data| data.len() == sectors * SECTOR);
                let Some(mut data) = read else {
                    self.failed = true;
                    return false;
                };
                data.truncate(bytes);
                self.hasher.update(&data);
                self.buf = data;
                self.pos = 0;
                self.lba += sectors as u64;
                self.left -= bytes as u64;
            }
            let count = (out.len() - done).min(self.buf.len() - self.pos);
            out[done..done + count].copy_from_slice(&self.buf[self.pos..self.pos + count]);
            done += count;
            self.pos += count;
        }
        true
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/slots/tests.rs"]
pub mod tests;
