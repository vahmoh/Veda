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
//! The driver's files are kept in `/home` (the service's `store`): on the
//! home disk, or in memory where there is none, as on a live system.
//! [`fetch`] says whether a computer has the room for them, before hundreds
//! of megabytes are fetched to find out.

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

/// The room the driver's files take at the most, kept as they are, of an
/// installer of `installer` bytes: twice its size. Of release 620.73.04,
/// whose installer is 393 MiB, 696 MiB are kept on a computer with cards of
/// both families: 1.8 times. `cargo automation nvidia` fails for a release
/// that keeps more.
pub fn store(installer: u64) -> u64 {
    installer.saturating_mul(2)
}

/// Where the driver's files are to be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// On the home disk, which has this many bytes free.
    Disk(u64),
    /// In memory, where `/home` is without a home disk.
    Memory,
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
    /// Its home disk has too little room free (how much has to be, in
    /// bytes).
    Disk(u64),
}

/// Whether the driver can be fetched, from an installer of `installer`
/// bytes and kept in `room`, on a computer with `total` bytes of memory of
/// which `free` are free: the computer has to be one that can give a GPU VM
/// its least; a home disk has to have room for the files ([`store`]); and
/// memory has to be free for what unpacking them takes, for what stays
/// Veda's ([`KEPT`]) and, without a home disk, for the files.
pub fn fetch(installer: u64, room: Room, total: u64, free: u64) -> Result<(), Short> {
    if total / 2 < LEAST {
        return Err(Short::Ever(2 * LEAST));
    }
    let in_memory = match room {
        Room::Disk(room) if room < store(installer) => return Err(Short::Disk(store(installer))),
        Room::Disk(_) => 0,
        Room::Memory => store(installer),
    };
    let needed = in_memory.saturating_add(UNPACKING).saturating_add(KEPT);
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
#[path = "../../../../validation/unit/services/compute/sizing/tests.rs"]
mod tests;
