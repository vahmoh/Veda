// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the mount holds of the VFS for the nodes in use, within a budget:
//! the least recently used goes first.
//!
//! Two things are held so, each by node id. The VFS's descriptors of open
//! files, of which a connection has a bounded number: each costs one. And
//! the whole files of a mount whose files do not change, mapped into the
//! guest: each costs its size, and is let go once nothing has read it for a
//! while ([`Lru::expire`]).
//!
//! What cannot be had again is *pinned*, and never goes to make room: the
//! descriptor of a file that has no name any more.

use std::collections::BTreeMap;

struct Item<T> {
    value: T,
    cost: u64,
    /// When it was last used.
    used: u64,
    pinned: bool,
}

/// What [`Lru::make_room`] did.
pub struct Room<T> {
    /// What went, for its holder to let go of (a descriptor to close).
    pub evicted: Vec<T>,
    /// Whether there is room now.
    pub fits: bool,
}

/// Values by node id, within a budget of their costs.
pub struct Lru<T> {
    items: BTreeMap<u64, Item<T>>,
    budget: u64,
    held: u64,
}

impl<T> Lru<T> {
    /// Nothing held, of a budget of `budget`.
    pub fn new(budget: u64) -> Lru<T> {
        Lru { items: BTreeMap::new(), budget, held: 0 }
    }

    /// Whether node `key`'s is held.
    pub fn contains(&self, key: u64) -> bool {
        self.items.contains_key(&key)
    }

    /// Node `key`'s, without counting as a use.
    pub fn peek(&self, key: u64) -> Option<&T> {
        self.items.get(&key).map(|item| &item.value)
    }

    /// Node `key`'s, used at `now`.
    pub fn get(&mut self, key: u64, now: u64) -> Option<&T> {
        let item = self.items.get_mut(&key)?;
        item.used = now;
        Some(&item.value)
    }

    /// Holds `value` of cost `cost` for node `key`, used at `now`; returns
    /// what was held for it before. The budget is the caller's to keep
    /// ([`Lru::make_room`]); a node's pin stays.
    pub fn insert(&mut self, key: u64, value: T, cost: u64, now: u64) -> Option<T> {
        let pinned = self.items.get(&key).is_some_and(|old| old.pinned);
        let old = self.items.insert(key, Item { value, cost, used: now, pinned });
        self.held = self.held.saturating_add(cost);
        old.map(|old| {
            self.held = self.held.saturating_sub(old.cost);
            old.value
        })
    }

    /// Lets go of node `key`'s.
    pub fn remove(&mut self, key: u64) -> Option<T> {
        let item = self.items.remove(&key)?;
        self.held = self.held.saturating_sub(item.cost);
        Some(item.value)
    }

    /// Pins node `key`'s: it never goes to make room, nor expires.
    pub fn pin(&mut self, key: u64) {
        if let Some(item) = self.items.get_mut(&key) {
            item.pinned = true;
        }
    }

    /// Node `key`'s can be had again after all: it goes in its turn.
    pub fn unpin(&mut self, key: u64) {
        if let Some(item) = self.items.get_mut(&key) {
            item.pinned = false;
        }
    }

    /// The least recently used that is not pinned.
    fn victim(&self) -> Option<u64> {
        self.items
            .iter()
            .filter(|(_, item)| !item.pinned)
            .min_by_key(|(key, item)| (item.used, **key))
            .map(|(key, _)| *key)
    }

    /// Lets go of the least recently used that is not pinned.
    pub fn evict(&mut self) -> Option<T> {
        self.victim().and_then(|key| self.remove(key))
    }

    /// Makes room for `cost` more: the least recently used go, until it
    /// fits or nothing that may go is left.
    pub fn make_room(&mut self, cost: u64) -> Room<T> {
        let mut evicted = Vec::new();
        if cost > self.budget {
            return Room { evicted, fits: false };
        }
        while self.held.saturating_add(cost) > self.budget {
            match self.evict() {
                Some(value) => evicted.push(value),
                None => return Room { evicted, fits: false },
            }
        }
        Room { evicted, fits: true }
    }

    /// When the one unused the longest was last used, of those not pinned.
    pub fn oldest(&self) -> Option<u64> {
        self.items.values().filter(|item| !item.pinned).map(|item| item.used).min()
    }

    /// Lets go of what was last used before `before` and is not pinned.
    pub fn expire(&mut self, before: u64) -> Vec<T> {
        let old: Vec<u64> =
            self.items.iter().filter(|(_, item)| !item.pinned && item.used < before).map(|(key, _)| *key).collect();
        old.into_iter().filter_map(|key| self.remove(key)).collect()
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/guests/linux/files/lru/tests.rs"]
mod tests;
