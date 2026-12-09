// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `disks` — what Veda knows of a disk it shares with other operating
//! systems, without the disk.
//!
//! An installed Veda lives in partitions of its own on a disk that may
//! hold Windows and Linux too, so every sector it writes is one a
//! partition table says is its own:
//!
//! * [`gpt`] reads a GUID partition table (UEFI 2.10, section 5.3), checks
//!   it, and changes it: both copies, the backup first, so that the disk
//!   has a whole table at every moment;
//! * [`kinds`] names the partitions of the operating systems a disk may be
//!   shared with, and Veda's own three: its system, its home and its
//!   language models;
//! * [`layout`] decides where an installation goes: in the largest free
//!   space, on a whole disk, or over the system of a Veda already there.
//!
//! The disk is whatever reads and writes sectors ([`Sectors`]): a driver's
//! disk in Veda, a file or memory ([`memory`]) in the host's tests. Nothing
//! here writes outside what its caller names, and a table it does not
//! wholly understand is refused, not repaired.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod gpt;
pub mod guid;
pub mod kinds;
pub mod layout;
pub mod memory;

pub use guid::Guid;

/// A mebibyte and a gibibyte, in bytes.
pub const MIB: u64 = 1 << 20;
pub const GIB: u64 = 1 << 30;

/// Why a disk did not read or write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskError {
    /// The device reported an error, or did not answer.
    Io,
    /// The sectors asked for are not all on the disk.
    OutOfRange,
}

impl core::fmt::Display for DiskError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            DiskError::Io => "the disk did not read or write",
            DiskError::OutOfRange => "beyond the end of the disk",
        })
    }
}

/// A disk: sectors that are read and written whole.
pub trait Sectors {
    /// Bytes in a sector: a power of two, 512 at least.
    fn sector_size(&self) -> u32;
    /// How many sectors the disk has.
    fn sectors(&self) -> u64;
    /// Reads whole sectors from sector `lba` on into `buf`, whose length
    /// is a multiple of the sector size.
    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), DiskError>;
    /// Writes `data`, whole sectors, from sector `lba` on.
    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), DiskError>;
    /// Makes what was written durable.
    fn flush(&mut self) -> Result<(), DiskError>;
}

impl<S: Sectors + ?Sized> Sectors for &mut S {
    fn sector_size(&self) -> u32 {
        (**self).sector_size()
    }

    fn sectors(&self) -> u64 {
        (**self).sectors()
    }

    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), DiskError> {
        (**self).read(lba, buf)
    }

    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), DiskError> {
        (**self).write(lba, data)
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        (**self).flush()
    }
}

/// Sectors `first` to `last` of a disk, both included: where a partition
/// is, or is to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub first: u64,
    pub last: u64,
}

impl Span {
    /// How many sectors it has.
    pub fn sectors(&self) -> u64 {
        self.last - self.first + 1
    }

    /// Whether it shares a sector with `other`.
    pub fn overlaps(&self, other: &Span) -> bool {
        self.first <= other.last && other.first <= self.last
    }
}
