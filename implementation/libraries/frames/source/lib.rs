// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `frames` — what the kernel's allocator of physical memory frames (4 KiB
//! each) is made of that does not depend on the kernel: searches of its
//! bitmap, which has a bit for each frame, set while the frame is in use,
//! and the pages it can take back when memory is short ([`discardable`]).
//!
//! In the bitmap, frame `f` is bit `f % 64` of word `f / 64`. The searches
//! ask for each word they look at, so that the kernel may have them take
//! frames it can take back for free ones.
//!
//! They look at a word at a time, so 64 frames in use cost one test. The
//! kernel looks for runs of free frames from the bottom of memory (DMA
//! buffers, and its heap's large allocations: among them the buffer of every
//! system call that carries more than 2 KiB), and what is in use below the
//! first run can be most of memory. Looked at a frame at a time, as they
//! were, hundreds of MiB in use made each search take most of a
//! millisecond, with the kernel's lock held.

#![no_std]

#[cfg(test)]
extern crate std;

pub mod discardable;

/// The first free frame of `from..frames`, `word(w)` being word `w` of the
/// bitmap.
pub fn next_free(word: impl Fn(usize) -> u64, from: u64, frames: u64) -> Option<u64> {
    let mut f = from;
    while f < frames {
        let w = (f / 64) as usize;
        // The word's frames below `f` count as in use.
        let used = word(w) | ((1u64 << (f % 64)) - 1);
        if used != u64::MAX {
            let free = w as u64 * 64 + (!used).trailing_zeros() as u64;
            return (free < frames).then_some(free);
        }
        f = (w as u64 + 1) * 64;
    }
    None
}

/// The first frame in use of `from..to`, `word(w)` being word `w` of the
/// bitmap.
pub fn first_used(word: impl Fn(usize) -> u64, from: u64, to: u64) -> Option<u64> {
    let mut f = from;
    while f < to {
        let w = (f / 64) as usize;
        let end = (w as u64 + 1) * 64;
        // The word's frames from `f` on, and before `to`.
        let mut used = word(w) & !((1u64 << (f % 64)) - 1);
        if to < end {
            used &= (1u64 << (to % 64)) - 1;
        }
        if used != 0 {
            return Some(w as u64 * 64 + used.trailing_zeros() as u64);
        }
        f = end;
    }
    None
}

/// The lowest run of `count` free frames (at least one) that starts at a
/// multiple of `align` and ends by frame `limit`, `word(w)` being word `w`
/// of the bitmap: its first frame.
pub fn find_run(word: impl Fn(usize) -> u64, count: u64, align: u64, limit: u64) -> Option<u64> {
    let align = align.max(1);
    let mut start = 0;
    loop {
        start = next_free(&word, start, limit)?.next_multiple_of(align);
        let end = start.checked_add(count)?;
        if end > limit {
            return None;
        }
        match first_used(&word, start, end) {
            // No run starting before the frame in use holds it.
            Some(used) => start = used + 1,
            None => return Some(start),
        }
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/frames/tests.rs"]
mod tests;
