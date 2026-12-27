// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::home::node`.

use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;

use super::*;
use crate::home::tests::Rng;

fn leaf() -> Page {
    let mut page = [0xAA; BLOCK];
    clear(&mut page, 0, 7, 42);
    page
}

fn valid(page: &Page) -> bool {
    is_valid(page, 0, 7, 42)
}

/// The items of a node are those of a map to which the same was done,
/// and it stays valid all along.
#[test]
fn a_node_holds_what_was_put_in() {
    let mut rng = Rng::new(1);
    for _ in 0..40 {
        let (mut page, mut map) = (leaf(), BTreeMap::new());
        for _ in 0..400 {
            let key = vec![rng.below(8) as u8; 1 + rng.below(20) as usize];
            let place = find(&page, &key);
            assert_eq!(place.is_ok(), map.contains_key(&key));
            if let Ok(i) = place {
                remove(&mut page, i);
                map.remove(&key);
            } else if let Err(i) = place {
                let value = vec![rng.next() as u8; rng.below(400) as usize];
                let used: usize = map.iter().map(|(k, v): (&Vec<u8>, &Vec<u8>)| size(k, v)).sum();
                let fits = insert(&mut page, i, &key, &value);
                assert_eq!(fits, used + size(&key, &value) <= ROOM);
                if fits {
                    map.insert(key, value);
                }
            }
            assert!(valid(&page));
            let items = (0..count(&page)).map(|i| (self::key(&page, i).to_vec(), value(&page, i).to_vec()));
            assert!(items.eq(map.clone()));
        }
    }
}

#[test]
fn the_largest_items_fit_four_times() {
    let mut page = leaf();
    for i in 0..4 {
        assert!(push(&mut page, &[i], &[i; MOST_ITEM - 7]));
    }
    assert!(!push(&mut page, &[4], &[]));
    assert!(valid(&page) && used(&page) == ROOM);
}

#[test]
fn keys_are_within_their_bounds_or_not() {
    let mut page = leaf();
    assert!(is_within(&page, b"z", Some(b"a")));
    assert!(push(&mut page, b"b", b"") && push(&mut page, b"d", b""));
    assert!(is_within(&page, b"b", Some(b"da")) && is_within(&page, b"", None));
    assert!(!is_within(&page, b"ba", None) && !is_within(&page, b"", Some(b"d")));
    // Above the leaves the first is empty, wherever the node is.
    clear(&mut page, 1, 7, 42);
    assert!(push(&mut page, b"", b"") && is_within(&page, b"z", Some(b"a")));
    assert!(push(&mut page, b"d", b"") && is_within(&page, b"d", None));
    assert!(!is_within(&page, b"da", None) && !is_within(&page, b"b", Some(b"d")));
}

/// Whatever a disk gives, what passes for a node can be read, changed
/// and copied without a panic.
#[test]
fn nothing_made_up_does_harm() {
    let mut rng = Rng::new(2);
    let mut passed = 0;
    for round in 0..60_000 {
        let mut page = leaf();
        for i in 0..1 + rng.below(5) as u8 {
            assert!(push(&mut page, &[i, 1, 2, 3], &vec![i; rng.below(60) as usize]));
        }
        // The head, the slots and the items, a few bytes at a time.
        for _ in 0..1 + rng.below(3) {
            let end = BLOCK - rng.below(200) as usize - 1;
            let at = if round % 2 == 0 { rng.below(40) as usize } else { end };
            page[at] = if rng.below(2) == 0 { rng.next() as u8 } else { page[at] ^ (1 << rng.below(8)) };
        }
        if !valid(&page) {
            continue;
        }
        passed += 1;
        let mut copied = [0; BLOCK];
        clear(&mut copied, 0, 7, 42);
        copy(&page, &mut copied);
        assert!(valid(&copied) && count(&copied) == count(&page));
        while count(&copied) > 0 {
            let i = rng.below(count(&copied) as u64) as usize;
            value_mut(&mut copied, i).fill(0xFF);
            remove(&mut copied, i);
            let _ = insert(&mut copied, 0, b"", &[0; 900]) && valid(&copied);
            if count(&copied) > 0 {
                remove(&mut copied, 0);
            }
            assert!(valid(&copied));
        }
    }
    assert!(passed > 1_000, "{passed} of the nodes passed");
}

/// Above the leaves, only pointers to nodes that are no newer, the first
/// with an empty key.
#[test]
fn a_node_above_the_leaves_holds_pointers() {
    let pointer = |generation| Pointer { block: 9, generation, sum: 0 }.bytes();
    let (good, new, short) = (&pointer(7)[..], &pointer(8)[..], &pointer(7)[1..]);
    for (key, value, good) in [(&b""[..], good, true), (b"", new, false), (b"", short, false), (b"a", good, false)] {
        let mut page = [0; BLOCK];
        clear(&mut page, 1, 7, 42);
        assert!(push(&mut page, key, value));
        assert_eq!(is_valid(&page, 1, 7, 42), good);
        assert!(!is_valid(&page, 0, 7, 42) && !is_valid(&page, 1, 6, 42) && !is_valid(&page, 1, 7, 43));
    }
}
