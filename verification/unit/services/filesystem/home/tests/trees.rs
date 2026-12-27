// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The tree of items by itself: one that is changed at random, whose keys
//! are long so that it soon has several levels, and trees made by hand
//! that no home would write.

use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU8, Ordering};
use std::format;

use proto::fs::FsError;

use super::check::gather;
use super::histories::Outcome;
use super::simulation::{SimulatedDisk, new_home, save};
use super::{Rng, each_seed};
use crate::home::items::{Item, LEVELS};
use crate::home::node::{self, MOST_ITEM, MOST_KEY, ROOM};
use crate::home::{BLOCK, Home, Operation, Pointer, Stop, checksum};

/// The key with this number: some are as long as any may be, and all are in
/// the order of their numbers. If these are at the `end`, the nodes above the
/// leaves need the keys whole and have room for few, so that a tree soon has
/// several levels.
fn key(number: u64, end: bool) -> Vec<u8> {
    let (before, length) = if end { (MOST_KEY - 24, 240) } else { (0, 8) };
    let mut key = vec![b'.'; before];
    key.extend(format!("{number:08}").bytes());
    key.resize([MOST_KEY, 100, 8][number as usize % 3].max(length + 8), b'.');
    key
}

/// A home with nothing in its tree, not even the root directory.
fn empty(blocks: u64) -> (Home, SimulatedDisk) {
    let (mut home, disk) = new_home(blocks);
    let root = home.run(&disk, 0, |operation| operation.next(&[], true)).unwrap().unwrap().0;
    change(&mut home, &disk, &[(root, None)].into()).unwrap();
    (home, disk)
}

/// Makes these changes at once, or none.
fn change(home: &mut Home, disk: &SimulatedDisk, changes: &BTreeMap<Vec<u8>, Option<Vec<u8>>>) -> Result<(), FsError> {
    home.run(disk, 0, |operation| {
        for (key, value) in changes {
            match value {
                Some(value) => operation.put(key.clone(), value.clone()),
                None => operation.remove(key.clone()),
            }
        }
        Ok(())
    })
}

/// The tree is what the map is, and its blocks are the only ones in use:
/// how many nodes it has.
fn check(home: &mut Home, disk: &SimulatedDisk, map: &BTreeMap<Vec<u8>, Vec<u8>>) -> Outcome<usize> {
    let (nodes, items) = gather(home, disk)?;
    if !items.iter().map(|(key, value)| (key, value)).eq(map) {
        return Err("the tree is not what was put in".into());
    }
    let fixed: u64 = home.fixed().iter().map(|(_, count)| count).sum();
    let used = home.blocks - home.space.free() - home.space.held();
    if used != fixed + nodes.len() as u64 {
        return Err(format!("{used} blocks are in use, for {} nodes", nodes.len()));
    }
    Ok(nodes.len())
}

/// Changes a tree at random, which grows and then shrinks, against a map:
/// how many levels it came to have.
fn live(seed: u64) -> Outcome<u8> {
    const NUMBERS: u64 = 4_000;
    let mut rng = Rng::new(seed);
    let (mut home, mut disk) = empty(8_000);
    let end = rng.chance(50);
    let is_all_in_memory = rng.chance(30);
    home.set_cache(if is_all_in_memory { 10_000 } else { 1 + rng.below(20) as usize });
    let mut map: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
    let mut most_levels = 0;
    for round in 0..160 {
        let near = rng.below(NUMBERS);
        let mut changes = BTreeMap::new();
        for _ in 0..1 + rng.below(80) {
            // Some near one another, and some anywhere.
            let number = if round % 2 == 0 { rng.below(NUMBERS) } else { (near + rng.below(60)) % NUMBERS };
            let key = key(number, end);
            if rng.chance(if round < 80 { 80 } else { 15 }) {
                // Many of the same length take one another's place.
                let most = (MOST_ITEM - 6 - key.len()) as u64;
                let size = if rng.chance(50) { 100 } else { rng.below(most + 1) };
                changes.insert(key, Some(rng.bytes(size as usize)));
            } else {
                // Mostly one that is there.
                let there = map.range(key.clone()..).next().map(|(key, _)| key.clone());
                changes.insert(there.filter(|_| rng.chance(90)).unwrap_or(key), None);
            }
        }
        change(&mut home, &disk, &changes).map_err(|error| format!("round {round}: {error}"))?;
        for (key, value) in changes {
            match value {
                Some(value) => _ = map.insert(key, value),
                None => _ = map.remove(&key),
            }
        }
        for _ in 0..10 {
            let key = key(rng.below(NUMBERS), end);
            let item = |(key, value): (&Vec<u8>, &Vec<u8>)| (key.clone(), value.clone());
            let near: (_, Option<Item>, Option<Item>) = (
                map.get(&key).cloned(),
                map.range(key.clone()..).next().map(item),
                map.range(..key.clone()).next_back().map(item),
            );
            let found = home.run(&disk, 0, |operation| {
                Ok((operation.get(&key)?, operation.next(&key, true)?, operation.last(&key, false)?))
            });
            if found != Ok(near) {
                return Err(format!("round {round}: {:?} is not found, or not what is beside it", key.escape_ascii()));
            }
        }
        if rng.chance(40) {
            save(&mut home, &mut disk);
        }
        most_levels = most_levels.max(home.level + 1);
        if round % 10 == 9 {
            let nodes = check(&mut home, &disk, &map).map_err(|error| format!("round {round}: {error}"))?;
            // Nodes with little in them are joined, if those beside them are
            // in memory.
            let bytes: usize = map.iter().map(|(key, value)| node::size(key, value)).sum();
            if is_all_in_memory && nodes > 4 + 4 * bytes / ROOM {
                return Err(format!("round {round}: {nodes} nodes hold {bytes} bytes"));
            }
        }
    }
    let all = map.keys().map(|key| (key.clone(), None)).collect();
    change(&mut home, &disk, &all).map_err(|error| format!("emptying it: {error}"))?;
    if check(&mut home, &disk, &BTreeMap::new())? != 1 || home.level != 0 {
        return Err("emptied, it has more than a root".into());
    }
    Ok(most_levels)
}

#[test]
fn a_tree_holds_what_was_put_in() {
    let most_levels = AtomicU8::new(0);
    let failures =
        each_seed(1..41, |seed| live(seed).map(|levels| _ = most_levels.fetch_max(levels, Ordering::Relaxed)));
    assert!(failures.is_empty(), "{failures:#?}");
    let most_levels = most_levels.into_inner();
    assert!(most_levels > 3, "{most_levels} levels");
}

/// Where the first items of a tree were, others can come, and the leaf they
/// are in be divided among them.
#[test]
fn what_comes_before_all_that_is_left_is_found() {
    let (mut home, disk) = empty(1000);
    let mut map = BTreeMap::new();
    for (numbers, value) in [(500..600, Some(vec![7; 300])), (500..550, None), (0..100, Some(vec![8; 300]))] {
        for number in numbers {
            let key = key(number, false);
            change(&mut home, &disk, &[(key.clone(), value.clone())].into()).unwrap();
            match &value {
                Some(value) => _ = map.insert(key, value.clone()),
                None => _ = map.remove(&key),
            }
        }
    }
    check(&mut home, &disk, &map).unwrap();
}

/// What comes in order, as names and runs of blocks often do, fills the
/// nodes.
#[test]
fn what_is_put_in_order_fills_the_nodes() {
    let (mut home, disk) = empty(4_000);
    let mut bytes = 0;
    for number in 0..3_000 {
        let item = (key(3 * number + 1, false), vec![7; 30]);
        bytes += node::size(&item.0, &item.1);
        change(&mut home, &disk, &[(item.0, Some(item.1))].into()).unwrap();
    }
    let (nodes, _) = gather(&mut home, &disk).unwrap();
    assert!(nodes.len() < bytes / (ROOM * 9 / 10), "{} nodes for {bytes} bytes", nodes.len());
}

/// Puts a node made by hand on a disk: what leads to it.
fn plant(disk: &mut SimulatedDisk, block: u64, level: u8, items: &[(&[u8], &[u8])]) -> Pointer {
    let mut page = [0; BLOCK];
    node::clear(&mut page, level, 0, block);
    assert!(items.iter().all(|(key, value)| node::push(&mut page, key, value)));
    disk.lose(block, page);
    Pointer { block, generation: 0, sum: checksum(&page) }
}

fn ask<T>(
    home: &mut Home,
    disk: &SimulatedDisk,
    work: impl Fn(&mut Operation) -> Result<T, Stop>,
) -> Result<T, FsError> {
    home.run(disk, 0, work)
}

/// Nodes that are as they were written, and that no home has: with nothing
/// in it, with a key of the place before or after, with a key twice or its
/// keys out of order, and in a block of the home's own.
#[test]
fn nodes_that_cannot_be_are_errors() {
    let leaves = [
        (601, &[][..]),
        (601, &[(&b"a"[..], &b"0"[..])]),
        (601, &[(b"t", b"0")]),
        (601, &[(b"n", b"0"), (b"n", b"1")]),
        (601, &[(b"o", b"0"), (b"n", b"1")]),
        (11, &[(b"n", b"0")]),
    ];
    for (block, items) in leaves {
        let (mut home, mut disk) = new_home(1000);
        let first = plant(&mut disk, 600, 0, &[(b"b", b"1"), (b"c", b"2")]).bytes();
        let wrong = plant(&mut disk, block, 0, items).bytes();
        let last = plant(&mut disk, 602, 0, &[(b"u", b"3"), (b"v", b"4")]).bytes();
        home.root = plant(&mut disk, 603, 1, &[(b"", &first), (b"m", &wrong), (b"t", &last)]);
        home.level = 1;
        home.space.mark(600, 4);
        let found = |home: &mut Home, key: &[u8]| ask(home, &disk, |operation| operation.get(key));
        assert_eq!(found(&mut home, b"c"), Ok(Some(b"2".to_vec())));
        assert_eq!(found(&mut home, b"n"), Err(FsError::Io));
        assert_eq!(ask(&mut home, &disk, |operation| operation.next(b"c", false)), Err(FsError::Io));
        assert_eq!(ask(&mut home, &disk, |operation| operation.last(b"u", false)), Err(FsError::Io));
        // Those beside it can still be changed, and what is left in them is
        // not joined with what is wrong.
        change(&mut home, &disk, &[(b"b".to_vec(), None), (b"u".to_vec(), None)].into()).unwrap();
        for (key, value) in [(b"b", None), (b"c", Some(b"2".to_vec())), (b"u", None), (b"v", Some(b"4".to_vec()))] {
            assert_eq!(found(&mut home, key), Ok(value));
        }
        // One with nothing in it may go.
        let left = if items.is_empty() { Ok(None) } else { Err(FsError::Io) };
        assert_eq!(found(&mut home, b"n"), left);
    }
}

/// A root with a single node below it goes with the last item.
#[test]
fn a_tree_that_was_emptied_can_be_filled_again() {
    let (mut home, mut disk) = new_home(1000);
    let leaf = plant(&mut disk, 600, 0, &[(b"b", b"1")]).bytes();
    (home.root, home.level) = (plant(&mut disk, 601, 1, &[(b"", &leaf)]), 1);
    home.space.mark(600, 2);
    let item = (b"a".to_vec(), b"2".to_vec());
    for (key, value) in [(b"b".to_vec(), None), (item.0.clone(), Some(item.1.clone()))] {
        change(&mut home, &disk, &[(key, value)].into()).unwrap();
        assert_eq!(home.level, 0);
    }
    assert_eq!(gather(&mut home, &disk).unwrap().1, [item]);
}

/// A tree made to have as many levels as one may, with every node on the way
/// full: it does not grow, and things can still be taken out.
#[test]
fn a_tree_with_the_most_levels_does_not_grow() {
    let (mut home, mut disk) = new_home(1000);
    let long = |a: u8, b: u8| {
        let mut key = vec![0; MOST_KEY];
        (key[0], key[1]) = (a, b);
        key
    };
    let value = [0; MOST_ITEM - 6 - MOST_KEY];
    let keys: Vec<_> = (1..5).map(|i| long(0, i)).collect();
    let mut pointer = plant(&mut disk, 600, 0, &keys.iter().map(|key| (&key[..], &value[..])).collect::<Vec<_>>());
    for level in 1..LEVELS {
        // The first leads down. The others are after all that is below it.
        let mut keys: Vec<_> = (0..15).map(|i| if i == 0 { Vec::new() } else { long(level, i) }).collect();
        keys[14].truncate(240);
        let below = pointer.bytes();
        let items: Vec<_> = keys.iter().map(|key| (&key[..], &below[..])).collect();
        pointer = plant(&mut disk, 600 + u64::from(level), level, &items);
    }
    (home.root, home.level) = (pointer, LEVELS - 1);
    home.space.mark(600, LEVELS.into());
    assert_eq!(change(&mut home, &disk, &[(long(0, 5), Some(value.to_vec()))].into()), Err(FsError::NoSpace));
    assert_eq!(change(&mut home, &disk, &[(long(0, 1), None)].into()), Ok(()));
    let found = ask(&mut home, &disk, |operation| Ok((operation.get(&long(0, 1))?, operation.get(&long(0, 2))?)));
    assert_eq!(found, Ok((None, Some(value.to_vec()))));
}
