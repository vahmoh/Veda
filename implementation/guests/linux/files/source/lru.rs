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

    /// Whether nothing is held.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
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
mod tests {
    use super::*;

    #[test]
    fn the_least_recently_used_goes_first() {
        let mut lru = Lru::new(3);
        for (key, now) in [(1, 10), (2, 20), (3, 30)] {
            assert!(lru.make_room(1).fits);
            assert_eq!(lru.insert(key, key * 100, 1, now), None);
        }
        // Node 1 is used again: node 2 is the oldest now.
        assert_eq!(lru.get(1, 40), Some(&100));
        assert_eq!(lru.peek(2), Some(&200));
        let room = lru.make_room(1);
        assert!(room.fits);
        assert_eq!(room.evicted, vec![200]);
        assert!(!lru.contains(2) && lru.contains(1) && lru.contains(3));
        assert_eq!(lru.get(2, 50), None);
        // Room for two more takes one more out.
        lru.insert(4, 400, 1, 50);
        let room = lru.make_room(2);
        assert_eq!((room.fits, room.evicted), (true, vec![300, 100]));
    }

    #[test]
    fn costs_count_against_the_budget() {
        let mut lru = Lru::new(100);
        lru.insert(1, "small", 10, 1);
        lru.insert(2, "large", 80, 2);
        assert!(lru.make_room(10).fits);
        // More than everything: nothing goes for what can never fit.
        let room = lru.make_room(101);
        assert!(!room.fits && room.evicted.is_empty());
        let room = lru.make_room(30);
        assert_eq!((room.fits, room.evicted), (true, vec!["small", "large"]));
        assert!(lru.is_empty());
        // What is held for a node again replaces what was, cost and all.
        lru.insert(1, "first", 60, 3);
        assert_eq!(lru.insert(1, "second", 50, 4), Some("first"));
        assert!(lru.make_room(50).fits);
        assert_eq!(lru.remove(1), Some("second"));
        assert_eq!(lru.remove(1), None);
        assert!(lru.make_room(100).fits);
    }

    #[test]
    fn what_is_pinned_stays() {
        let mut lru = Lru::new(2);
        lru.insert(1, 'a', 1, 1);
        lru.insert(2, 'b', 1, 2);
        lru.pin(1);
        lru.pin(99);
        let room = lru.make_room(1);
        assert_eq!((room.fits, room.evicted), (true, vec!['b']));
        // Nothing else may go.
        lru.insert(3, 'c', 1, 3);
        lru.pin(3);
        let room = lru.make_room(1);
        assert!(!room.fits && room.evicted.is_empty());
        assert_eq!(lru.evict(), None);
        assert_eq!(lru.expire(u64::MAX), vec![]);
        // A pin outlasts what is held anew for its node, not its removal.
        lru.insert(1, 'd', 1, 4);
        assert_eq!(lru.evict(), None);
        assert_eq!(lru.remove(1), Some('d'));
        lru.insert(1, 'e', 1, 5);
        assert_eq!(lru.evict(), Some('e'));
        // And what is no longer pinned goes too.
        lru.unpin(3);
        assert_eq!(lru.evict(), Some('c'));
    }

    #[test]
    fn what_was_not_used_for_a_while_expires() {
        let mut lru = Lru::new(10);
        assert_eq!(lru.oldest(), None);
        lru.insert(1, 'a', 1, 100);
        lru.insert(2, 'b', 1, 200);
        lru.insert(3, 'c', 1, 300);
        assert_eq!(lru.oldest(), Some(100));
        assert_eq!(lru.expire(100), vec![]);
        lru.get(1, 250);
        assert_eq!(lru.expire(250), vec!['b']);
        assert_eq!(lru.oldest(), Some(250));
        assert_eq!(lru.expire(1000), vec!['a', 'c']);
        assert!(lru.is_empty());
    }
}
