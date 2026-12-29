// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What is mapped in a guest's memory, and what was unmapped that the
//! devices given to the guest may still reach.
//!
//! A unit of the IOMMU remembers where it found a device's memory until it is
//! told to forget it, and may fail to. So what is unmapped is *held* until
//! every unit has confirmed that it forgot it: it stays with the guest, lest
//! its pages be freed and used for something else, and nothing is mapped in
//! its place, where a device would still find the old pages. The units are
//! told again with whatever changes next, and once all of them confirm it,
//! all that is held goes.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::ops::Range;

use abi::Error;

/// The mappings of a guest's memory, each an `M`, by guest-physical address.
pub struct Mappings<M> {
    /// What is mapped: by start, where it ends, and the mapping.
    mapped: BTreeMap<u64, (u64, M)>,
    /// What was unmapped and is held, and where it was.
    held: Vec<(Range<u64>, M)>,
}

impl<M> Mappings<M> {
    pub const fn new() -> Mappings<M> {
        Mappings { mapped: BTreeMap::new(), held: Vec::new() }
    }

    /// What is mapped, and where.
    pub fn iter(&self) -> impl Iterator<Item = (Range<u64>, &M)> {
        self.mapped.iter().map(|(&start, (end, mapping))| (start..*end, mapping))
    }

    /// Makes sure that something can be mapped in `range`: `AlreadyExists`
    /// if something is. If what was mapped there is held, the units are told
    /// once more ([`Mappings::commit`] says what `tell` is, and what comes
    /// back): `Busy` if they do not confirm that they forgot it.
    pub fn make_room(&mut self, range: &Range<u64>, tell: impl FnOnce(bool) -> bool) -> Result<Vec<M>, Error> {
        if self.mapped.range(..range.end).next_back().is_some_and(|(_, &(end, _))| end > range.start) {
            return Err(Error::AlreadyExists);
        }
        if !self.held.iter().any(|(held, _)| held.start < range.end && range.start < held.end) {
            return Ok(Vec::new());
        }
        let gone = self.commit(tell);
        if gone.is_empty() { Err(Error::Busy) } else { Ok(gone) }
    }

    /// Maps `mapping` in `range`, where there is room for it
    /// ([`Mappings::make_room`]).
    pub fn map(&mut self, range: Range<u64>, mapping: M) {
        self.mapped.insert(range.start, (range.end, mapping));
    }

    /// Unmaps what is mapped inside `range`, whole mappings alone, and says
    /// where they were. They are held from now on.
    pub fn unmap(&mut self, range: Range<u64>) -> Result<Vec<Range<u64>>, Error> {
        let inside: Vec<_> = self.mapped.range(range.clone()).map(|(&start, &(end, _))| start..end).collect();
        if inside.is_empty() {
            return Err(Error::NotFound);
        }
        if inside.iter().any(|mapped| mapped.end > range.end) {
            return Err(Error::InvalidArgs);
        }
        for at in &inside {
            if let Some((_, mapping)) = self.mapped.remove(&at.start) {
                self.hold(at.clone(), mapping);
            }
        }
        Ok(inside)
    }

    /// Holds `mapping`, which the devices may have reached in `range`, though
    /// it is not mapped there (any more, or in the end).
    pub fn hold(&mut self, range: Range<u64>, mapping: M) {
        self.held.push((range, mapping));
    }

    /// Has the devices see what changed: `tell` tells the units, which it
    /// has to if something was unmapped that they may remember (its
    /// argument), and says whether every one of them forgot it. Returns what
    /// no device reaches any more: all that was held, if they did.
    #[must_use = "what no device reaches any more goes once no processor does"]
    pub fn commit(&mut self, tell: impl FnOnce(bool) -> bool) -> Vec<M> {
        if !tell(!self.held.is_empty()) {
            return Vec::new();
        }
        core::mem::take(&mut self.held).into_iter().map(|(_, mapping)| mapping).collect()
    }
}

impl<M> Default for Mappings<M> {
    fn default() -> Mappings<M> {
        Mappings::new()
    }
}

#[cfg(test)]
#[path = "../../../../validation/unit/kernel/virtualization/mappings/tests.rs"]
mod tests;
