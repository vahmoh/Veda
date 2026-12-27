// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::home::space`.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::home::tests::Rng;

/// The free count of every group is that of its bits.
fn check(space: &Space) {
    for group in &space.groups {
        assert_eq!(group.free, group.busy.iter().map(|word| word.count_zeros()).sum::<u32>());
    }
    assert_eq!(space.free, space.groups.iter().map(|group| u64::from(group.free)).sum::<u64>());
}

/// Blocks taken and let go at random, against sets of numbers: no block
/// is given out that is in use, or that one of the last two commits
/// has, and none is lost.
#[test]
fn no_block_is_taken_too_early_or_lost() {
    const BLOCKS: u64 = 1000;
    for seed in 1..20 {
        let mut rng = Rng::new(seed);
        let mut space = Space::new(BLOCKS, 128);
        // Blocks in use, and those held back with their generation.
        let mut used: BTreeMap<u64, bool> = BTreeMap::new();
        let mut held: BTreeMap<u64, u64> = BTreeMap::new();
        // Runs of these that are kept until they are allowed.
        let mut kept: Vec<(u64, u64)> = Vec::new();
        let mut generation = 1;
        for _ in 0..2_000 {
            match rng.below(12) {
                0..=4 => {
                    let most = 1 + rng.below(40);
                    let Some((start, count)) = space.take(rng.below(BLOCKS + 10), most) else {
                        assert_eq!(space.free(), 0);
                        continue;
                    };
                    assert!((1..=most).contains(&count) && start + count <= BLOCKS);
                    for block in start..start + count {
                        assert!(!held.contains_key(&block) && used.insert(block, true).is_none());
                    }
                }
                5..=7 => {
                    let Some((&start, _)) = used.range(rng.below(BLOCKS)..).next() else { continue };
                    let most = 1 + rng.below(90);
                    let run = used.range(start..).map(|(&block, _)| block).zip(start..);
                    let count = run.take_while(|(a, b)| a == b).take(most as usize).count() as u64;
                    assert!(space.give(start, count, generation));
                    for block in start..start + count {
                        if used.remove(&block) == Some(false) {
                            held.insert(block, generation);
                        }
                    }
                }
                8 => {
                    // Some of what is fresh is written before its commit.
                    let block = rng.below(BLOCKS);
                    space.settle(block, 1);
                    used.entry(block).and_modify(|fresh| *fresh = false);
                }
                9 => {
                    let Some((start, count)) = kept.pop() else { continue };
                    space.allow(start, count);
                    (start..start + count).for_each(|block| _ = held.remove(&block));
                }
                10 => {
                    // Of blocks in use none are kept back.
                    let (start, count) = (rng.below(BLOCKS - 20), 1 + rng.below(20));
                    space.keep(start, count);
                    for block in (start..start + count).filter(|block| !used.contains_key(block)) {
                        if let std::collections::btree_map::Entry::Vacant(entry) = held.entry(block) {
                            entry.insert(u64::MAX);
                            kept.push((block, 1));
                        }
                    }
                }
                _ => {
                    for g in 0..space.groups.len() {
                        let (page, free) = space.bitmap(g);
                        let mut said = Space::new(BLOCKS, 128);
                        assert_eq!(said.load(g, &page), free);
                        for block in (128 * g as u64..BLOCKS).take(128) {
                            assert_eq!(said.is_marked(block, 1), used.contains_key(&block));
                        }
                    }
                    space.seal();
                    assert_eq!(space.changed().count(), 0);
                    used.values_mut().for_each(|fresh| *fresh = false);
                    let least = 1 + rng.below(10);
                    let long = space.release(generation - 1, least);
                    let mut gone: BTreeSet<u64> =
                        held.iter().filter(|(_, held_in)| **held_in < generation).map(|(&block, _)| block).collect();
                    for &(start, count) in &long {
                        assert!(count >= least);
                        for block in start..start + count {
                            assert!(gone.remove(&block));
                            held.insert(block, u64::MAX);
                        }
                    }
                    kept.extend(long);
                    // No run that is as long was left out.
                    let is_start = |block: &&u64| !(0..least).all(|i| gone.contains(&(**block + i)));
                    assert!(gone.iter().all(|block| is_start(&block) || block % 128 + least > 128));
                    held.retain(|block, _| !gone.contains(block));
                    generation += 1;
                }
            }
            check(&space);
            assert_eq!(space.held(), held.len() as u64);
            assert_eq!(space.free(), BLOCKS - used.len() as u64 - held.len() as u64);
        }
    }
}

#[test]
fn what_is_not_in_use_cannot_be_let_go() {
    let mut space = Space::new(300, 128);
    space.mark(10, 5);
    space.seal();
    assert!(!space.give(9, 2, 1) && !space.give(14, 2, 1) && !space.give(299, 5, 1));
    assert!(space.give(10, 5, 1));
    // Once is enough, held back as they are.
    assert!(!space.give(12, 1, 2));
    assert!(space.is_marked(10, 5) && !space.is_marked(10, 6) && !space.is_marked(299, 2));
}

/// Next to the block asked for, else the first whole run, else the
/// longest near by.
#[test]
fn runs_are_taken_near_and_whole() {
    let mut space = Space::new(64 * 100, 64);
    assert_eq!(space.take(100, 28), Some((100, 28)));
    assert_eq!(space.take(97, 32), Some((128, 32)));
    assert_eq!(space.take(128, 32), Some((160, 32)));
    // Of what is left only single blocks are free, but for one pair and
    // a run too far to be looked for.
    space.mark(0, 6400);
    let single: BTreeSet<u64> = (0..100).map(|g| 64 * g + 7).collect();
    for &block in single.iter().chain(&[210, 211]).chain(&(5010..5042).collect::<Vec<_>>()) {
        assert!(space.give(block, 1, 1));
    }
    assert_eq!(space.release(1, 33), []);
    assert_eq!(space.take(130, 32), Some((210, 2)));
    assert_eq!(space.take(130, 32), Some((135, 1)));
    assert_eq!(space.take(4900, 32), Some((5010, 32)));
    // Round the end, to the first free block.
    for _ in 0..99 {
        let (block, count) = space.take(6399, 1).unwrap();
        assert!(count == 1 && single.contains(&block));
    }
    assert_eq!((space.take(0, 1), space.free()), (None, 0));
}
