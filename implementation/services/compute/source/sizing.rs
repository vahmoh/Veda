// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How much of the computer the GPU VM is given while it runs, and how
//! much of it the driver's files take.
//!
//! Its memory is its own from the moment it starts until it stops (a card
//! reaches the guest's memory without Veda in between, so none of it can
//! be taken back or lent meanwhile): it is sized to what programs that
//! compute commonly need beside the card's own memory, and to what the
//! computer can spare, and the service stops the GPU VM when nothing has
//! run for a while.
//!
//! The driver's files are kept in memory too (the service's `store` says
//! why), from when they are fetched until the computer is restarted or
//! they are removed: [`fetch`] says whether a computer has the memory for
//! them, before hundreds of megabytes are fetched to find out.

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// The least memory the GPU VM runs programs in: Linux, the driver and the
/// libraries of a small CUDA program.
pub const LEAST: u64 = 2 * GIB;
/// The most it is given, whatever the computer has.
pub const MOST: u64 = 32 * GIB;
/// What stays Veda's whatever the GPU VM takes.
pub const KEPT: u64 = GIB;

/// The memory the GPU VM is given, in MiB, on a computer with `total`
/// bytes of memory of which `free` are free: half the computer's, no more
/// than what is free but for [`KEPT`], and no more than [`MOST`], in whole
/// multiples of 2 MiB. `None` where that is less than [`LEAST`]: the
/// computer cannot spare the memory now.
pub fn memory(total: u64, free: u64) -> Option<u64> {
    let bytes = (total / 2).min(free.saturating_sub(KEPT)).min(MOST);
    (bytes >= LEAST).then_some(bytes / (2 * MIB) * 2)
}

/// What unpacking an installer takes beside what is kept of it: the window
/// of its compressed stream, which NVIDIA's asks for whole
/// (`nvidia::installer::limits::WINDOW`).
const UNPACKING: u64 = 128 * MIB;

/// The memory the driver's files take at the most, kept in memory as they
/// are, of an installer of `installer` bytes: twice its size. Of release
/// 620.73.04, whose installer is 393 MiB, 696 MiB are kept on a computer
/// with cards of both families: 1.8 times. `cargo automation nvidia` fails
/// for a release that keeps more.
pub fn store(installer: u64) -> u64 {
    installer.saturating_mul(2)
}

/// Why a computer cannot take the driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Short {
    /// It has too little memory for a GPU VM, whatever is free: the
    /// driver's files would be of no use on it (the memory it takes, in
    /// bytes).
    Ever(u64),
    /// Too little of its memory is free now (how much has to be, in
    /// bytes).
    Now(u64),
}

/// Whether the driver can be fetched, from an installer of `installer`
/// bytes, on a computer with `total` bytes of memory of which `free` are
/// free: the computer has to be one that can give a GPU VM its least, and
/// has to have free what the files take ([`store`]), what unpacking them
/// takes, and what stays Veda's ([`KEPT`]).
pub fn fetch(installer: u64, total: u64, free: u64) -> Result<(), Short> {
    if total / 2 < LEAST {
        return Err(Short::Ever(2 * LEAST));
    }
    let needed = store(installer).saturating_add(UNPACKING).saturating_add(KEPT);
    if free < needed {
        return Err(Short::Now(needed));
    }
    Ok(())
}

/// The processors the GPU VM is given, of the computer's `count`: half of
/// them, at least one and at most sixteen. A program that computes on a
/// card needs few; the ones that read and prepare its data need some.
pub fn processors(count: u32) -> u32 {
    (count / 2).clamp(1, 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gpu_vm_takes_half_of_what_the_computer_can_spare() {
        // 16 GiB, mostly free: half.
        assert_eq!(memory(16 * GIB, 14 * GIB), Some(8 * 1024));
        // 16 GiB with 6 free: what is free but for Veda's share.
        assert_eq!(memory(16 * GIB, 6 * GIB), Some(5 * 1024));
        // A large computer: no more than the most.
        assert_eq!(memory(256 * GIB, 250 * GIB), Some(32 * 1024));
        // Too little to spare.
        assert_eq!(memory(16 * GIB, 2 * GIB), None);
        assert_eq!(memory(3 * GIB, 3 * GIB), None);
        assert_eq!(memory(0, 0), None);
        // Whole multiples of 2 MiB.
        assert_eq!(memory(16 * GIB, 4 * GIB + 3 * MIB), Some(3 * 1024 + 2));
    }

    #[test]
    fn the_driver_is_fetched_where_there_is_memory_for_it() {
        // NVIDIA's installer of release 620.73.04, and what is kept of it.
        let installer = 412_406_429;
        assert!(store(installer) >= 696 * MIB && store(installer) < GIB);
        // It takes what is kept, the unpacking and Veda's share: 1.9 GiB.
        let needed = store(installer) + 128 * MIB + GIB;
        assert_eq!(fetch(installer, 16 * GIB, 14 * GIB), Ok(()));
        assert_eq!(fetch(installer, 8 * GIB, needed), Ok(()));
        assert_eq!(fetch(installer, 8 * GIB, needed - 1), Err(Short::Now(needed)));
        assert_eq!(fetch(installer, 16 * GIB, GIB), Err(Short::Now(needed)));
        // A computer that could never give a GPU VM its least is told so,
        // whatever is free.
        assert_eq!(fetch(installer, 3 * GIB, 3 * GIB), Err(Short::Ever(4 * GIB)));
        assert_eq!(fetch(installer, 4 * GIB - 1, 4 * GIB - 1), Err(Short::Ever(4 * GIB)));
        assert_eq!(fetch(installer, 4 * GIB, 3 * GIB), Ok(()));
        // A test's small file takes little more than Veda's share.
        assert_eq!(fetch(MIB, 6 * GIB, GIB + 130 * MIB), Ok(()));
        assert_eq!(fetch(u64::MAX, u64::MAX, u64::MAX), Ok(()));
    }

    #[test]
    fn the_gpu_vm_takes_half_the_processors() {
        assert_eq!([1, 2, 4, 12, 64].map(processors), [1, 1, 2, 6, 16]);
    }
}
