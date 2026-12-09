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
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    fn list(numbers: &[u64]) -> Vec<u8> {
        numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
    }

    fn added(before: &[u64], number: u64) -> Vec<u64> {
        let mut out = [0u8; SIZE];
        let written = with(&list(before), number, &mut out);
        numbers(&out[..written]).collect()
    }

    #[test]
    fn an_installation_is_written_down_once() {
        assert!(!contains(&[], 7));
        assert_eq!(added(&[], 7), [7]);
        assert_eq!(added(&[7], 9), [7, 9]);
        assert_eq!(added(&[7, 9], 7), [9, 7]);
        assert!(contains(&list(&[7, 9]), 9));
        assert!(!contains(&list(&[7, 9]), 8));
        // Bytes that are no whole number are none.
        assert!(!contains(&[1, 0, 0, 0], 1));
        assert_eq!(added(&[], 0), [0]);
    }

    #[test]
    fn the_oldest_make_room() {
        let full: Vec<u64> = (100..100 + MOST as u64).collect();
        let after = added(&full, 5);
        assert_eq!(after.len(), MOST);
        assert_eq!(after[0], 101);
        assert_eq!(after[MOST - 1], 5);
        // More than the firmware should ever hold of them.
        let more: Vec<u64> = (0..100).collect();
        let after = added(&more, 500);
        assert_eq!(after.len(), MOST);
        assert_eq!((after[0], after[MOST - 1]), (69, 500));
        // One already in a full list takes no one's place.
        let after = added(&full, 110);
        assert_eq!(after.len(), MOST);
        assert_eq!((after[0], after[MOST - 1]), (100, 110));
    }
}
