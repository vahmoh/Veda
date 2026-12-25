// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Which blocks are in use: one bit for each, in groups of as many as a
//! bitmap on the disk covers.
//!
//! A block that is let go is held back until the commit after the one that
//! let it go is on the disk. So nothing is written over what either of the
//! last two commits uses, and if the disk lost the last one after all, the
//! one before it is whole. Only a block that no commit has, taken since the
//! last one and not written to yet, is free again at once.
//!
//! Others are held back for as long as someone says ([`Space::keep`],
//! [`Space::release`]): blocks that the drive is being told are free, which
//! would lose what is written to them meanwhile, and those of an old home
//! while its files are moved to a new one beside it.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;

use super::{Page, set, u64_at, zeros};

/// The most blocks in a group: as many as a block has bits, 128 MiB.
pub const GROUP: u32 = 8 * super::BLOCK as u32;
/// Groups with free blocks that are searched for a whole run before the
/// longest found is taken.
const SEARCHED: usize = 8;

/// One bit for each block of a group, the lowest of the first word first.
type Bits = Box<[u64]>;

struct Group {
    /// The blocks that cannot be taken: in use, or held back. (So are those
    /// of the last group that are past the end of the disk.)
    busy: Bits,
    /// How many can.
    free: u32,
    /// Those taken since the last commit and not written to yet.
    fresh: Option<Bits>,
    /// Those held back, by the generation that let them go.
    held: Vec<(u64, Bits)>,
    /// Those held back until someone allows that they are taken.
    kept: Option<Bits>,
    /// Its bitmap on the disk is out of date.
    is_changed: bool,
}

impl Group {
    /// Those of word `word` that are held back, for one reason or the other.
    fn held(&self, word: usize) -> u64 {
        let kept = self.kept.as_ref().map_or(0, |kept| kept[word]);
        self.held.iter().fold(kept, |all, (_, held)| all | held[word])
    }

    /// The word of those kept until they are allowed.
    fn kept_mut(&mut self, word: usize) -> &mut u64 {
        let none = || vec![0; self.busy.len()].into_boxed_slice();
        &mut self.kept.get_or_insert_with(none)[word]
    }
}

/// Which blocks are in use.
pub struct Space {
    /// Blocks on the disk, and in a group.
    blocks: u64,
    size: u64,
    groups: Vec<Group>,
    /// Blocks that can be taken, and those held back.
    free: u64,
    held: u64,
}

impl Space {
    /// `blocks` free blocks, in groups of `size`: a multiple of 64, at most
    /// [`GROUP`].
    pub fn new(blocks: u64, size: u32) -> Space {
        let size = u64::from(size);
        let group = |g| {
            let count = size.min(blocks - g * size);
            let mut busy = vec![0; (size / 64) as usize].into_boxed_slice();
            for (_, word, bits) in words(size, count, size - count) {
                busy[word] |= bits;
            }
            Group { busy, free: count as u32, fresh: None, held: Vec::new(), kept: None, is_changed: false }
        };
        Space { blocks, size, groups: (0..blocks.div_ceil(size)).map(group).collect(), free: blocks, held: 0 }
    }

    /// Blocks in a group.
    pub fn size(&self) -> u32 {
        self.size as u32
    }

    /// Blocks that can be taken.
    pub fn free(&self) -> u64 {
        self.free
    }

    /// Blocks that were let go and cannot be taken yet.
    pub fn held(&self) -> u64 {
        self.held
    }

    /// Marks blocks as in use, whether they are already or not.
    pub fn mark(&mut self, start: u64, count: u64) {
        for (group, word, bits) in words(self.size, start, count) {
            let Some(group) = self.groups.get_mut(group) else { return };
            let new = (bits & !group.busy[word]).count_ones();
            group.busy[word] |= bits;
            group.is_changed = true;
            group.free -= new;
            self.free -= u64::from(new);
        }
    }

    /// Whether every one of these blocks is in use.
    pub fn is_marked(&self, start: u64, count: u64) -> bool {
        words(self.size, start, count)
            .all(|(group, word, bits)| self.groups.get(group).is_some_and(|group| group.busy[word] & bits == bits))
    }

    /// Takes up to `most` blocks in a row, from `near` on if it can: as
    /// many as that if the groups searched have them, and else the most
    /// they have. `None` if no block is free.
    pub fn take(&mut self, near: u64, most: u64) -> Option<(u64, u64)> {
        let near = if near < self.blocks { near } else { 0 };
        let first = (near / self.size) as usize;
        let mut found: Option<(u64, u64)> = None;
        let mut searched = 0;
        // Once round, and at the end the first group whole.
        'groups: for i in 0..=self.groups.len() {
            let g = (first + i) % self.groups.len();
            let group = &self.groups[g];
            if group.free == 0 {
                continue;
            }
            let mut from = if i == 0 { near % self.size } else { 0 };
            while let Some((start, count)) = run(&group.busy, from, most, false) {
                if found.is_none_or(|(_, longest)| count > longest) {
                    found = Some((g as u64 * self.size + start, count));
                }
                if count == most {
                    break 'groups;
                }
                from = start + count;
            }
            searched += 1;
            if searched >= SEARCHED && found.is_some() {
                break;
            }
        }
        let (start, count) = found?;
        self.mark(start, count);
        for (group, word, bits) in words(self.size, start, count) {
            let group = &mut self.groups[group];
            let none = || vec![0; group.busy.len()].into_boxed_slice();
            group.fresh.get_or_insert_with(none)[word] |= bits;
        }
        Some((start, count))
    }

    /// Blocks taken since the last commit are being written: let go, they
    /// are held back too, so that no other write to them is under way with
    /// this one.
    pub fn settle(&mut self, start: u64, count: u64) {
        for (group, word, bits) in words(self.size, start, count) {
            if let Some(fresh) = self.groups.get_mut(group).and_then(|group| group.fresh.as_mut()) {
                fresh[word] &= !bits;
            }
        }
    }

    /// Lets blocks go, in `generation`. False if one was not in use: then
    /// what is known of them is wrong.
    #[must_use]
    pub fn give(&mut self, start: u64, count: u64, generation: u64) -> bool {
        for (group, word, bits) in words(self.size, start, count) {
            let Some(group) = self.groups.get_mut(group) else { return false };
            if group.busy[word] & !group.held(word) & bits != bits {
                return false;
            }
            group.is_changed = true;
            let mut fresh = 0;
            if let Some(all) = &mut group.fresh {
                fresh = all[word] & bits;
                all[word] &= !fresh;
            }
            group.busy[word] &= !fresh;
            group.free += fresh.count_ones();
            self.free += u64::from(fresh.count_ones());
            let others = bits & !fresh;
            if others == 0 {
                continue;
            }
            if group.held.last().is_none_or(|(last, _)| *last != generation) {
                group.held.push((generation, vec![0; group.busy.len()].into_boxed_slice()));
            }
            if let Some((_, held)) = group.held.last_mut() {
                held[word] |= others;
            }
            self.held += u64::from(others.count_ones());
        }
        true
    }

    /// What was let go in `generation` or before can be taken again, but for
    /// runs of `least` blocks or more: these are kept back until they are
    /// [allowed](Self::allow).
    pub fn release(&mut self, generation: u64, least: u64) -> Vec<(u64, u64)> {
        let mut long = Vec::new();
        for (g, group) in self.groups.iter_mut().enumerate() {
            let mut gone: Option<Bits> = None;
            group.held.retain(|(held_in, held)| {
                if *held_in > generation {
                    return true;
                }
                match &mut gone {
                    Some(gone) => gone.iter_mut().zip(held).for_each(|(gone, held)| *gone |= held),
                    None => gone = Some(held.clone()),
                }
                false
            });
            let Some(mut gone) = gone else { continue };
            let mut at = 0;
            while let Some((start, count)) = run(&gone, at, u64::MAX, true) {
                at = start + count;
                if count >= least {
                    long.push((g as u64 * self.size + start, count));
                    for (_, word, bits) in words(self.size, start, count) {
                        gone[word] &= !bits;
                        *group.kept_mut(word) |= bits;
                    }
                }
            }
            let count: u32 = gone.iter().map(|gone| gone.count_ones()).sum();
            group.busy.iter_mut().zip(&gone).for_each(|(busy, gone)| *busy &= !gone);
            group.free += count;
            self.free += u64::from(count);
            self.held -= u64::from(count);
        }
        long
    }

    /// Keeps blocks back that are free, until they are
    /// [allowed](Self::allow). On the disk they are free.
    pub fn keep(&mut self, start: u64, count: u64) {
        for (group, word, bits) in words(self.size, start, count) {
            let Some(group) = self.groups.get_mut(group) else { return };
            let new = bits & !group.busy[word];
            group.busy[word] |= new;
            *group.kept_mut(word) |= new;
            group.free -= new.count_ones();
            self.free -= u64::from(new.count_ones());
            self.held += u64::from(new.count_ones());
        }
    }

    /// Blocks that were kept back can be taken.
    pub fn allow(&mut self, start: u64, count: u64) {
        for (group, word, bits) in words(self.size, start, count) {
            let Some(group) = self.groups.get_mut(group) else { return };
            let freed = group.kept.as_ref().map_or(0, |kept| kept[word] & bits);
            *group.kept_mut(word) &= !freed;
            group.busy[word] &= !freed;
            group.free += freed.count_ones();
            self.free += u64::from(freed.count_ones());
            self.held -= u64::from(freed.count_ones());
        }
    }

    /// The groups whose bitmaps on the disk are out of date.
    pub fn changed(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.groups.len()).filter(|&g| self.groups[g].is_changed)
    }

    /// The bitmap of a group for the disk, and how many blocks are free in
    /// it. What is held back is free there: the commit does not use it.
    pub fn bitmap(&self, g: usize) -> (Rc<Page>, u16) {
        let mut page = zeros();
        let bytes = Rc::make_mut(&mut page);
        let mut free = 0;
        for (word, busy) in self.groups[g].busy.iter().enumerate() {
            let held = self.groups[g].held(word);
            free += (!busy | held).count_ones();
            set(bytes, 8 * word, &(busy & !held).to_le_bytes());
        }
        (page, free as u16)
    }

    /// Reads the bitmap of a group nothing is known of yet: how many blocks
    /// are free in it.
    pub fn load(&mut self, g: usize, page: &Page) -> u16 {
        let group = &mut self.groups[g];
        let before = group.free;
        group.free = 0;
        for (word, busy) in group.busy.iter_mut().enumerate() {
            *busy |= u64_at(page, 8 * word);
            group.free += busy.count_zeros();
        }
        self.free -= u64::from(before - group.free);
        group.free as u16
    }

    /// A commit has all of this: what was taken is no longer fresh, and the
    /// bitmaps are up to date.
    pub fn seal(&mut self) {
        for group in &mut self.groups {
            group.fresh = None;
            group.is_changed = false;
        }
    }

    /// Every bitmap is to be written.
    pub fn change_all(&mut self) {
        self.groups.iter_mut().for_each(|group| group.is_changed = true);
    }
}

/// The words that hold the bits of `count` blocks from `start` on, in
/// groups of `size`: the group, the word in it, and those bits.
fn words(size: u64, start: u64, count: u64) -> impl Iterator<Item = (usize, usize, u64)> {
    let end = start + count;
    let mut at = start;
    core::iter::from_fn(move || {
        if at >= end {
            return None;
        }
        let bit = at % size;
        let count = (64 - bit % 64).min(end - at);
        let bits = u64::MAX >> (64 - count) << (bit % 64);
        let word = ((at / size) as usize, (bit / 64) as usize, bits);
        at += count;
        Some(word)
    })
}

/// The first bits in a row from bit `from` on that are set, or that are not,
/// up to `most` of them: where, and how many.
fn run(bits: &[u64], from: u64, most: u64, set: bool) -> Option<(u64, u64)> {
    let start = find(bits, from, set)?;
    let end = start.saturating_add(most).min(64 * bits.len() as u64);
    let next = find(&bits[..end.div_ceil(64) as usize], start, !set);
    Some((start, next.unwrap_or(end).min(end) - start))
}

/// The first bit from `from` on that is set, or that is not.
fn find(bits: &[u64], from: u64, set: bool) -> Option<u64> {
    let mut mask = u64::MAX << (from % 64);
    for (word, &bits) in bits.iter().enumerate().skip((from / 64) as usize) {
        let found = if set { bits } else { !bits } & mask;
        if found != 0 {
            return Some(64 * word as u64 + u64::from(found.trailing_zeros()));
        }
        mask = u64::MAX;
    }
    None
}

#[cfg(test)]
mod tests {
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
                        let mut gone: BTreeSet<u64> = held
                            .iter()
                            .filter(|(_, held_in)| **held_in < generation)
                            .map(|(&block, _)| block)
                            .collect();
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
}
