// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The bridge's window: the range of the guest's physical address space,
//! beyond its RAM, where the VMOs its programs map go (`VMO_MAP`).
//!
//! A mapping takes the free range that fits it best (the shortest one long
//! enough), from its start; unmapping frees its range again, joined with
//! the free ranges beside it. The free ranges are kept by start and by
//! length, so that each of these takes time logarithmic in the number of
//! ranges, however many mappings the guest makes.
//!
//! Unmapping is two steps, so that a range is never another mapping's
//! while the kernel unmaps it: [`Window::unuse`] takes the range out of use
//! (it is then neither used nor free: no other mapping takes it, no other
//! unmapping finds it), and once it is unmapped [`Window::free`] frees it,
//! or, if it could not be, [`Window::reuse`] puts it back in use. The
//! window remembers what each range maps, by the number the bridge gives
//! it, for the bridge to know as it unmaps the range.

use alloc::collections::{BTreeMap, BTreeSet};
use core::ops::Range;

/// The ranges of the window, free and in use.
#[derive(Debug, Clone)]
pub struct Window {
    /// The free ranges: by start, their lengths.
    free: BTreeMap<u64, u64>,
    /// The free ranges by length, then start.
    by_length: BTreeSet<(u64, u64)>,
    /// The ranges in use: by start, their lengths and what they map.
    used: BTreeMap<u64, (u64, u64)>,
}

impl Window {
    /// A window of `range`, all of it free.
    pub fn new(range: Range<u64>) -> Window {
        let mut w = Window { free: BTreeMap::new(), by_length: BTreeSet::new(), used: BTreeMap::new() };
        if range.end > range.start {
            w.insert_free(range.start, range.end - range.start);
        }
        w
    }

    /// Takes `len` bytes for a mapping of `object`: their start, from the
    /// shortest free range that is long enough (`None` if none is).
    pub fn take(&mut self, len: u64, object: u64) -> Option<u64> {
        if len == 0 {
            return None;
        }
        let &(length, start) = self.by_length.range((len, 0)..).next()?;
        self.remove_free(start, length);
        if length > len {
            self.insert_free(start + len, length - len);
        }
        self.used.insert(start, (len, object));
        Some(start)
    }

    /// Takes the range in use at `start` out of use, if it is `len` bytes
    /// long, and says what it maps: it is then neither used nor free, until
    /// it is freed ([`Window::free`]) or used again ([`Window::reuse`]).
    /// `None` if there is no such range.
    pub fn unuse(&mut self, start: u64, len: u64) -> Option<u64> {
        let &(used, object) = self.used.get(&start)?;
        if used != len {
            return None;
        }
        self.used.remove(&start);
        Some(object)
    }

    /// Frees a range taken out of use: joined with the free ranges that end
    /// where it starts and start where it ends.
    pub fn free(&mut self, start: u64, len: u64) {
        let (mut start, mut len) = (start, len);
        if let Some((&before, &before_len)) = self.free.range(..start).next_back()
            && before + before_len == start
        {
            self.remove_free(before, before_len);
            (start, len) = (before, before_len + len);
        }
        if let Some(&after_len) = self.free.get(&(start + len)) {
            self.remove_free(start + len, after_len);
            len += after_len;
        }
        self.insert_free(start, len);
    }

    /// Puts a range taken out of use back in use (its mapping of `object`
    /// stayed).
    pub fn reuse(&mut self, start: u64, len: u64, object: u64) {
        self.used.insert(start, (len, object));
    }

    fn insert_free(&mut self, start: u64, len: u64) {
        self.free.insert(start, len);
        self.by_length.insert((len, start));
    }

    fn remove_free(&mut self, start: u64, len: u64) {
        self.free.remove(&start);
        self.by_length.remove(&(len, start));
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/driver-virtual-machine/window/tests.rs"]
mod tests;
