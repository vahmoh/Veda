// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Where the guest's RAM is in its address space.
//!
//! The guest's RAM is one VMO, which the guest has in at most two parts:
//! the first at address 0, up to where the architecture's machine has its
//! devices below 4 GiB, and what does not fit there above 4 GiB, as a PC
//! has the memory its devices' addresses displace. A guest with a few
//! hundred MiB, as the driver VM has, has the first part alone; one that
//! runs programs with gigabytes of data, as the GPU VM does, has both.
//!
//! The monitor reaches the VMO as one mapping, so an address of the
//! guest's is an offset into it ([`Ram::offset`]): its own in the first
//! part, and in the second what follows the first.

use core::ops::Range;

/// A page of the guest's.
const PAGE: u64 = 4096;

/// The guest's RAM: `low` bytes at address 0, and the rest at `high`
/// (empty: none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ram {
    low: u64,
    high: Range<u64>,
}

impl Ram {
    /// `size` bytes of RAM (whole pages) for a machine that has RAM from 0
    /// up to `low_end` at most and then in `high_room`: below as much as
    /// fits, the rest above. `None`: not whole pages, none at all, or more
    /// than the machine has room for.
    pub fn new(size: u64, low_end: u64, high_room: Range<u64>) -> Option<Ram> {
        if size == 0 || !size.is_multiple_of(PAGE) {
            return None;
        }
        let low = size.min(low_end);
        let rest = size - low;
        let end = high_room.start.checked_add(rest).filter(|&end| end <= high_room.end || rest == 0)?;
        Some(Ram { low, high: high_room.start..if rest == 0 { high_room.start } else { end } })
    }

    /// All of it, in bytes.
    pub fn size(&self) -> u64 {
        self.low + (self.high.end - self.high.start)
    }

    /// Where the first part ends (it starts at 0).
    pub fn low_end(&self) -> u64 {
        self.low
    }

    /// Where the second part is (empty: there is none).
    pub fn high(&self) -> Range<u64> {
        self.high.clone()
    }

    /// Its parts: where each is in the guest, and from which offset of the
    /// VMO.
    pub fn parts(&self) -> impl Iterator<Item = Part> {
        let low = Part { address: 0, offset: 0, len: self.low };
        let high = Part { address: self.high.start, offset: self.low, len: self.high.end - self.high.start };
        [low, high].into_iter().filter(|p| p.len != 0)
    }

    /// The offset in the VMO of the `len` bytes at address `gpa`, if they
    /// are RAM, all in one part.
    pub fn offset(&self, gpa: u64, len: u64) -> Option<u64> {
        let end = gpa.checked_add(len)?;
        self.parts().find(|p| gpa >= p.address && end <= p.address + p.len).map(|p| p.offset + (gpa - p.address))
    }
}

/// A part of the guest's RAM: `len` bytes at `address`, which are the
/// VMO's from `offset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub address: u64,
    pub offset: u64,
    pub len: u64,
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/driver-virtual-machine/ram/tests.rs"]
mod tests;
