// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_files::lru`.

use super::*;

impl<T> Lru<T> {
    /// Whether nothing is held.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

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
