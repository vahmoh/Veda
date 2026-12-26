// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the guest makes Veda keep for it, within its budget.
//!
//! Its budget of memory is in bytes. Every memory object (VMO) counts
//! there by its size: what its pages may come to, as the guest writes into
//! it and maps it, and Veda's services map what it hands them. Those count
//! that
//!
//! * the guest made, until they are gone, whoever has them;
//! * others made, while the guest has a handle to them or maps them, or a
//!   message it wrote carries them that no one has read yet.
//!
//! The messages it wrote that no one has read yet have a budget of their
//! own, of what is in them and what the kernel keeps for them and for their
//! handles: a guest whose programs took all the memory it may still answers
//! Veda and tells it things (which keys were pressed).
//!
//! What the guest makes and writes, the monitor makes and writes for it, so
//! the kernel counts it as the monitor's ([`MadeInfo`]), beside what that
//! had made before the guest ran (the guest's RAM). So nothing leaves the
//! budget by going round through a channel, whether its other end is the
//! guest's own or a service's that keeps what it gets, or never reads. The
//! VMOs of others' that the guest has, this ledger counts, by the kernel's
//! ids of them (koids).
//!
//! And the guest's mappings are counted, as each takes the monitor's and
//! the kernel's books (the page tables of its processors and its devices).

use alloc::collections::BTreeMap;

use abi::{Error, MadeInfo};

/// A VMO of another's that the guest has.
#[derive(Debug)]
struct Received {
    size: u64,
    /// The guest's handles to it, and its mappings of it.
    uses: u32,
}

/// The guest's books: what it makes Veda keep, and its budget.
#[derive(Debug)]
pub struct Ledger {
    /// The most bytes of memory.
    limit: u64,
    /// The most bytes of messages that no one has read yet.
    max_unread: u64,
    /// The bytes of memory the monitor made before the guest ran.
    before: u64,
    /// Others' VMOs, by koid, and the bytes they come to.
    received: BTreeMap<u64, Received>,
    received_bytes: u64,
    /// Mappings, and the most.
    mappings: u32,
    max_mappings: u32,
}

impl Ledger {
    /// A ledger of `limit` bytes of memory, `max_unread` bytes of messages
    /// and `max_mappings` mappings for a guest that has not run yet, `made`
    /// being what the monitor made until now.
    pub fn new(limit: u64, max_unread: u64, max_mappings: u32, made: MadeInfo) -> Ledger {
        Ledger {
            limit,
            max_unread,
            before: made.memory,
            received: BTreeMap::new(),
            received_bytes: 0,
            mappings: 0,
            max_mappings,
        }
    }

    /// The bytes of memory that count, `made` being what the monitor made
    /// until now.
    pub fn counted(&self, made: MadeInfo) -> u64 {
        made.memory.saturating_sub(self.before).saturating_add(made.carried).saturating_add(self.received_bytes)
    }

    /// Whether `bytes` more of memory fit the budget.
    pub fn fits(&self, made: MadeInfo, bytes: u64) -> bool {
        self.counted(made).checked_add(bytes).is_some_and(|all| all <= self.limit)
    }

    /// Whether the guest may write a message of `bytes` bytes.
    pub fn may_write(&self, made: MadeInfo, bytes: u64) -> bool {
        made.messages.checked_add(bytes).is_some_and(|all| all <= self.max_unread)
    }

    /// A message brings the guest a handle to VMO `koid`, of `size` bytes,
    /// which another made: `LimitReached`, and nothing counted, if it does
    /// not fit the budget.
    pub fn received(&mut self, made: MadeInfo, koid: u64, size: u64) -> Result<(), Error> {
        if !self.received.contains_key(&koid) {
            if !self.fits(made, size) {
                return Err(Error::LimitReached);
            }
            self.received.insert(koid, Received { size, uses: 0 });
            self.received_bytes += size;
        }
        self.used(koid);
        Ok(())
    }

    /// The guest has another handle to `koid`, or maps it once more. (Of an
    /// object that is no other's VMO, the ledger knows nothing.)
    pub fn used(&mut self, koid: u64) {
        if let Some(r) = self.received.get_mut(&koid) {
            r.uses += 1;
        }
    }

    /// A handle of the guest's to `koid`, or a mapping of it, is gone.
    pub fn let_go(&mut self, koid: u64) {
        let Some(r) = self.received.get_mut(&koid) else { return };
        r.uses -= 1;
        if r.uses == 0 {
            self.received_bytes -= r.size;
            self.received.remove(&koid);
        }
    }

    /// The guest maps `koid`: `LimitReached` beyond the most mappings.
    pub fn mapped(&mut self, koid: u64) -> Result<(), Error> {
        if self.mappings >= self.max_mappings {
            return Err(Error::LimitReached);
        }
        self.mappings += 1;
        self.used(koid);
        Ok(())
    }

    /// A mapping of `koid` is gone.
    pub fn unmapped(&mut self, koid: u64) {
        self.mappings -= 1;
        self.let_go(koid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;
    /// The guest's RAM, which the monitor makes before the ledger.
    const RAM: u64 = 512 * MIB;

    /// What the monitor made, of which `memory` bytes for the guest.
    fn made(memory: u64) -> MadeInfo {
        MadeInfo { memory: RAM + memory, ..MadeInfo::default() }
    }

    fn ledger() -> Ledger {
        Ledger::new(64 * MIB, 8 * MIB, 2, made(0))
    }

    #[test]
    fn what_the_guest_made_counts_and_its_ram_does_not() {
        let l = ledger();
        assert_eq!(l.counted(made(0)), 0);
        assert_eq!(l.counted(made(48 * MIB)), 48 * MIB);
        assert!(l.fits(made(48 * MIB), 16 * MIB));
        assert!(!l.fits(made(48 * MIB), 16 * MIB + 1));
        assert!(!l.fits(made(0), u64::MAX));
        // Others' memory in its unread messages is kept for it too.
        let carried = MadeInfo { carried: 10 * MIB, ..made(48 * MIB) };
        assert!(l.fits(carried, 6 * MIB));
        assert!(!l.fits(carried, 6 * MIB + 1));
    }

    #[test]
    fn messages_have_a_budget_of_their_own() {
        let l = ledger();
        let unread = |messages, memory| MadeInfo { messages, ..made(memory) };
        // Whatever memory the guest has, it may write.
        assert!(l.may_write(unread(0, 64 * MIB), 8 * MIB));
        assert!(l.may_write(unread(5 * MIB, 0), 3 * MIB));
        assert!(!l.may_write(unread(5 * MIB, 0), 3 * MIB + 1));
        assert!(!l.may_write(unread(9 * MIB, 0), 0));
        // And whatever it wrote, it may have memory.
        assert!(l.fits(unread(9 * MIB, 0), 64 * MIB));
    }

    #[test]
    fn what_others_made_counts_once_while_the_guest_has_it() {
        let mut l = ledger();
        let none = made(0);
        l.received(none, 1, 16 * MIB).unwrap();
        assert_eq!(l.counted(none), 16 * MIB);
        // A second message with it, a duplicate, and a mapping.
        l.received(none, 1, 16 * MIB).unwrap();
        l.used(1);
        l.mapped(1).unwrap();
        assert_eq!(l.counted(none), 16 * MIB);
        // Its handles closed, the mapping keeps it.
        for _ in 0..3 {
            l.let_go(1);
            assert_eq!(l.counted(none), 16 * MIB);
        }
        l.unmapped(1);
        assert_eq!(l.counted(none), 0);
        assert!(l.received.is_empty());
    }

    #[test]
    fn nothing_is_received_beyond_the_budget() {
        let mut l = ledger();
        let own = made(40 * MIB);
        assert_eq!(l.received(own, 1, 32 * MIB), Err(Error::LimitReached));
        assert_eq!(l.counted(own), 40 * MIB);
        // Refused, it is not the ledger's: closing it takes nothing off.
        l.let_go(1);
        l.received(own, 2, 24 * MIB).unwrap();
        assert_eq!(l.counted(own), 64 * MIB);
        // What it has already, it may have again.
        l.received(own, 2, 24 * MIB).unwrap();
        assert_eq!(l.received(own, 3, 1), Err(Error::LimitReached));
        // It let go of something of its own.
        l.received(made(0), 3, 1).unwrap();
    }

    #[test]
    fn mappings_are_counted_whatever_they_map() {
        let mut l = ledger();
        // One of the guest's own VMOs, which the kernel counts.
        l.mapped(0).unwrap();
        l.received(made(0), 1, MIB).unwrap();
        l.mapped(1).unwrap();
        assert_eq!(l.mapped(1), Err(Error::LimitReached));
        l.let_go(1);
        assert_eq!(l.counted(made(0)), MIB, "a mapping refused is none");
        l.unmapped(0);
        l.mapped(1).unwrap();
        l.unmapped(1);
        l.unmapped(1);
        assert_eq!(l.counted(made(0)), 0);
    }
}
