// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The installations a loader knows of, kept in a variable of Veda's own:
//! their numbers ([`Installed::installation`](crate::Installed)), each a
//! little-endian `u64`, the oldest first.
//!
//! A loader tells the firmware of an installation once, and writes its
//! number down: a person who then moves Veda among the systems the
//! computer starts, or takes it out of them, is not overruled the next
//! time a loader runs.

/// The most numbers kept: the oldest make room.
pub const MOST: usize = 32;
/// The bytes of a list of that many.
pub const SIZE: usize = MOST * 8;

fn numbers(list: &[u8]) -> impl Iterator<Item = u64> + '_ {
    list.as_chunks::<8>().0.iter().map(|number| u64::from_le_bytes(*number))
}

/// Whether `list` has `number`.
pub fn contains(list: &[u8], number: u64) -> bool {
    numbers(list).any(|known| known == number)
}

/// Writes into `out` the list `list` with `number` as its newest; returns
/// the bytes written.
pub fn with(list: &[u8], number: u64, out: &mut [u8; SIZE]) -> usize {
    let kept = numbers(list).filter(|&known| known != number).count();
    let mut at = 0;
    for known in numbers(list).filter(|&known| known != number).skip((kept + 1).saturating_sub(MOST)).chain([number]) {
        out[at..at + 8].copy_from_slice(&known.to_le_bytes());
        at += 8;
    }
    at
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/bootorder/record/tests.rs"]
mod tests;
