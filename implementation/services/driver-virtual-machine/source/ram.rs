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
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn a_small_guest_has_one_part() {
        let ram = Ram::new(256 << 20, 3 * GIB, 4 * GIB..64 * GIB).unwrap();
        assert_eq!((ram.size(), ram.low_end()), (256 << 20, 256 << 20));
        assert!(ram.high().is_empty());
        assert_eq!(ram.parts().collect::<Vec<_>>(), vec![Part { address: 0, offset: 0, len: 256 << 20 }]);
        assert_eq!(ram.offset(0x1000, 0x2000), Some(0x1000));
        assert_eq!(ram.offset((256 << 20) - 1, 1), Some((256 << 20) - 1));
        assert_eq!(ram.offset((256 << 20) - 1, 2), None);
        assert_eq!(ram.offset(4 * GIB, 1), None);
        // Up to where the machine's devices are, it is still one.
        assert!(Ram::new(3 * GIB, 3 * GIB, 4 * GIB..64 * GIB).unwrap().high().is_empty());
    }

    #[test]
    fn what_does_not_fit_below_goes_above_4_gib() {
        let ram = Ram::new(8 * GIB, 3 * GIB, 4 * GIB..64 * GIB).unwrap();
        assert_eq!((ram.size(), ram.low_end(), ram.high()), (8 * GIB, 3 * GIB, 4 * GIB..9 * GIB));
        assert_eq!(
            ram.parts().collect::<Vec<_>>(),
            vec![
                Part { address: 0, offset: 0, len: 3 * GIB },
                Part { address: 4 * GIB, offset: 3 * GIB, len: 5 * GIB }
            ]
        );
        // The second part's bytes follow the first's in the VMO.
        assert_eq!(ram.offset(4 * GIB, 8), Some(3 * GIB));
        assert_eq!(ram.offset(9 * GIB - 8, 8), Some(8 * GIB - 8));
        assert_eq!(ram.offset(9 * GIB - 8, 9), None);
        // Nothing is RAM between the parts, and nothing spans them.
        assert_eq!(ram.offset(3 * GIB, 1), None);
        assert_eq!(ram.offset(3 * GIB - 4, 8), None);
        assert_eq!(ram.offset(u64::MAX - 4, 8), None);
    }

    #[test]
    fn a_guest_has_no_more_than_the_machine_has_room_for() {
        assert_eq!(Ram::new(63 * GIB, 3 * GIB, 4 * GIB..64 * GIB).map(|r| r.high()), Some(4 * GIB..64 * GIB));
        assert_eq!(Ram::new(63 * GIB + 4096, 3 * GIB, 4 * GIB..64 * GIB), None);
        // A machine without room above has what fits below.
        assert!(Ram::new(3 * GIB, 3 * GIB, 0..0).is_some());
        assert_eq!(Ram::new(3 * GIB + 4096, 3 * GIB, 0..0), None);
        assert_eq!(Ram::new(0, 3 * GIB, 4 * GIB..64 * GIB), None);
        assert_eq!(Ram::new(4097, 3 * GIB, 4 * GIB..64 * GIB), None);
    }
}
