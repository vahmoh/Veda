// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! One request to a home. What it changes is worked out first, reading what
//! it needs, and only then made, all of it or nothing.
//!
//! So a request that needs a block that is not in memory waits for it
//! without holding up others: it has changed nothing, and is run again once
//! the block is there ([`Home::attempt`], [`Home::arrived`]).
//!
//! It also asks for all the room it may need before it changes anything, so
//! that a commit never runs out.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::ops::Bound;

use proto::fs::FsError;

use super::items::{CLEAR, HOME, Item, LEVELS, key, split};
use super::{Attempt, Home, Page, Stop, Wanted, node, read_block};
use crate::slots::Disk;

/// A node that is divided leaves room in either half for so many bytes of
/// items more, at the least.
const ROOM_LEFT: u64 = (node::ROOM / 2 - 3 * node::MOST_ITEM / 2) as u64;

/// What one request waits for. It is kept until the request is done.
#[derive(Default)]
pub struct Waiting {
    wanted: Vec<Wanted>,
    /// What the disk did not give, or gave wrong. Another request tries
    /// again.
    bad: Vec<Wanted>,
    /// What came for it. If it leaves memory before the rest is there, it
    /// need not be read again, and again.
    came: BTreeMap<u64, (Wanted, Rc<Page>)>,
}

impl Waiting {
    /// The blocks to read before it is run again.
    pub fn wanted(&self) -> &[Wanted] {
        &self.wanted
    }
}

/// A request at work.
pub struct Operation<'a> {
    pub(super) home: &'a mut Home,
    waiting: &'a mut Waiting,
    /// When it is made.
    pub(super) now: i64,
    /// The items to put into the tree, and those to take out, by key.
    changes: BTreeMap<Vec<u8>, Option<Vec<u8>>>,
    /// Contents to be written, by the blocks they go to, with their
    /// checksums; and the runs of blocks taken for them, and let go.
    pub(super) pages: BTreeMap<u64, (Rc<Page>, u32)>,
    pub(super) taken: Vec<(u64, u64)>,
    pub(super) freed: Vec<(u64, u64)>,
    pub(super) next_object: u64,
    pub(super) contents_at: u64,
    /// Blocks that have to stay free after it, for removals.
    pub(super) leaves: u64,
}

impl Home {
    /// Runs a request, made at `now` (in nanoseconds of UTC since 1970; no
    /// two are made at the same time): what it comes to, or
    /// [`Stop::Wait`] if it has to be run again once what it
    /// [wants](Waiting::wanted) has [arrived](Self::arrived). `work` may
    /// thus run many times, and only the last counts.
    pub fn attempt<T>(
        &mut self,
        waiting: &mut Waiting,
        now: i64,
        work: impl FnOnce(&mut Operation) -> Attempt<T>,
    ) -> Attempt<T> {
        waiting.wanted.clear();
        let (next_object, contents_at, leaves) = (self.next_object, self.contents_at, self.reserve());
        let mut operation = Operation {
            home: self,
            waiting,
            now,
            changes: BTreeMap::new(),
            pages: BTreeMap::new(),
            taken: Vec::new(),
            freed: Vec::new(),
            next_object,
            contents_at,
            leaves,
        };
        let done = work(&mut operation).and_then(|done| operation.make().map(|()| done));
        if done.is_err() {
            operation.undo();
        }
        if !matches!(done, Err(Stop::Wait)) {
            self.cache.trim();
        }
        done
    }

    /// Takes in what was read for a request; `None` if the disk did not
    /// give it.
    pub fn arrived(&mut self, waiting: &mut Waiting, wanted: Wanted, page: Option<Rc<Page>>) {
        match page.filter(|page| wanted.is(page)) {
            // What is not on the disk yet is newer than what was read.
            Some(page) if !self.cache.is_unwritten(wanted.block()) => {
                waiting.came.insert(wanted.block(), (wanted, page.clone()));
                self.cache.add_read(&wanted, page);
            }
            Some(_) => {}
            None => waiting.bad.push(wanted),
        }
    }

    /// Runs a request to its end, waiting for the disk each time.
    pub fn run<T>(
        &mut self,
        disk: &dyn Disk,
        now: i64,
        work: impl Fn(&mut Operation) -> Attempt<T>,
    ) -> Result<T, FsError> {
        let mut waiting = Waiting::default();
        loop {
            match self.attempt(&mut waiting, now, &work) {
                Ok(done) => return Ok(done),
                Err(Stop::Failed(error)) => return Err(error),
                Err(Stop::Wait) if waiting.wanted.is_empty() => return Err(FsError::Io),
                Err(Stop::Wait) => {
                    for wanted in core::mem::take(&mut waiting.wanted) {
                        self.arrived(&mut waiting, wanted, read_block(disk, wanted.block()));
                    }
                }
            }
        }
    }

    /// A block that is wanted, if it is in memory; else it is noted that it
    /// has to be read.
    pub(super) fn block(&mut self, waiting: &mut Waiting, wanted: Wanted) -> Attempt<Rc<Page>> {
        if let Some(page) = self.cache.get(&wanted) {
            return Ok(page);
        }
        // What is here and not on the disk yet is something else.
        let is_other = self.cache.is_unwritten(wanted.block());
        if is_other || waiting.bad.contains(&wanted) || !self.is_usable(wanted.block(), 1) {
            return Err(FsError::Io.into());
        }
        if let Some((_, page)) = waiting.came.get(&wanted.block()).filter(|(came, _)| *came == wanted) {
            self.cache.add_read(&wanted, page.clone());
            return Ok(page.clone());
        }
        if !waiting.wanted.contains(&wanted) {
            waiting.wanted.push(wanted);
        }
        Err(Stop::Wait)
    }
}

impl Operation<'_> {
    /// Lets the request use room that is kept for removals: it takes little,
    /// and has to be made even if the disk is full.
    pub fn may_use_reserve(&mut self) {
        self.leaves = self.home.reserve() / 2;
    }

    /// Makes the changes, all of them, if that is possible now.
    fn make(&mut self) -> Attempt<()> {
        if self.changes.is_empty() {
            return Ok(());
        }
        if self.home.read_only {
            return Err(FsError::ReadOnly.into());
        }
        let nodes = self.nodes()?;
        if self.home.space.free() < nodes + self.leaves {
            return Err(FsError::NoSpace.into());
        }
        let free = self.home.space.free();
        let made = self.change_tree().and_then(|()| {
            debug_assert!(free <= self.home.space.free() + nodes, "more than the {nodes} nodes asked for");
            self.freed.iter().try_for_each(|&(start, count)| self.home.let_go(start, count))
        });
        if let Err(error) = made {
            self.home.spoil();
            return Err(error.into());
        }
        for (block, (page, sum)) in core::mem::take(&mut self.pages) {
            self.home.cache.add_contents(block, page, sum);
            self.home.unwritten.insert(block);
        }
        self.home.next_object = self.next_object;
        self.home.contents_at = self.contents_at;
        self.home.changed = true;
        let list = key(HOME, CLEAR, &[])..key(HOME, CLEAR + 1, &[]);
        self.home.has_to_clear |= self.changes.range(list).any(|(_, value)| value.is_some());
        Ok(())
    }

    /// How many new nodes the changes may take at the most. After this the
    /// nodes on the way of each are in memory, and every item to take out is
    /// there.
    fn nodes(&mut self) -> Attempt<u64> {
        let (mut ways, mut leaves, mut bytes) = (BTreeSet::<u64>::new(), BTreeSet::<u64>::new(), 0);
        let mut absent = Vec::new();
        for (key, value) in &self.changes {
            let leaf = self.home.leaf(self.waiting, key, false)?;
            match value {
                Some(value) => {
                    leaves.extend(leaf.way().last());
                    bytes += node::size(key, value) as u64;
                }
                None if node::find(&leaf.page, key).is_err() => {
                    absent.push(key.clone());
                    continue;
                }
                None => {}
            }
            ways.extend(leaf.way());
        }
        for key in absent {
            self.changes.remove(&key);
        }
        let levels = u64::from(self.home.level) + 1;
        if !leaves.is_empty() && levels + 2 > LEVELS.into() {
            return Err(FsError::NoSpace.into());
        }
        // Each node on the ways is copied once. Each leaf that is given
        // items may be divided once, and once more for so many bytes, and
        // with it a node on every level, and a new root come over them.
        let divided = leaves.len() as u64 + bytes / ROOM_LEFT;
        Ok(ways.len() as u64 + divided * (levels + 1))
    }

    fn change_tree(&mut self) -> Result<(), FsError> {
        // What is put in comes first: that never empties a node, so that
        // the ways found above hold until all of it is in.
        for (key, value) in &self.changes {
            if let Some(value) = value {
                self.home.put(key, value)?;
            }
        }
        for (key, _) in self.changes.iter().filter(|(_, value)| value.is_none()) {
            self.home.remove(key)?;
        }
        Ok(())
    }

    /// Gives back the blocks taken for contents that are not kept.
    fn undo(&mut self) {
        for (start, count) in core::mem::take(&mut self.taken) {
            if !self.home.space.give(start, count, self.home.generation) {
                self.home.spoil();
            }
        }
    }

    /// Takes up to `most` blocks in a row for contents, from `near` on if
    /// it can.
    pub(super) fn take(&mut self, near: u64, most: u64) -> Attempt<(u64, u64)> {
        let (start, count) = self.home.space.take(near, most).ok_or(FsError::NoSpace)?;
        self.taken.push((start, count));
        self.contents_at = start + count;
        Ok((start, count))
    }

    /// A block of contents, as this request has them.
    pub(super) fn contents_block(&mut self, block: u64, sum: u32) -> Attempt<Rc<Page>> {
        match self.pages.get(&block) {
            Some((page, _)) => Ok(page.clone()),
            None => self.home.block(self.waiting, Wanted::contents(block, sum)),
        }
    }

    // The items of the tree, as this request has changed them.

    pub(super) fn get(&mut self, key: &[u8]) -> Attempt<Option<Vec<u8>>> {
        match self.changes.get(key) {
            Some(value) => Ok(value.clone()),
            None => self.home.get(self.waiting, key),
        }
    }

    pub(super) fn put(&mut self, key: Vec<u8>, value: Vec<u8>) {
        self.changes.insert(key, Some(value));
    }

    pub(super) fn remove(&mut self, key: Vec<u8>) {
        self.changes.insert(key, None);
    }

    /// The first item after `key`, or with it if `inclusive`.
    pub(super) fn next(&mut self, key: &[u8], inclusive: bool) -> Attempt<Option<Item>> {
        let (mut key, mut inclusive) = (key.to_vec(), inclusive);
        loop {
            let kept = self.home.next(self.waiting, &key, inclusive)?;
            let from = if inclusive { Bound::Included(&key[..]) } else { Bound::Excluded(&key[..]) };
            match self.changes.range::<[u8], _>((from, Bound::Unbounded)).next() {
                Some((changed, value)) if kept.as_ref().is_none_or(|(kept, _)| changed <= kept) => {
                    if let Some(value) = value {
                        return Ok(Some((changed.clone(), value.clone())));
                    }
                    (key, inclusive) = (changed.clone(), false);
                }
                _ => return Ok(kept),
            }
        }
    }

    /// The last item before `key`, or with it if `inclusive`.
    pub(super) fn last(&mut self, key: &[u8], inclusive: bool) -> Attempt<Option<Item>> {
        let (mut key, mut inclusive) = (key.to_vec(), inclusive);
        loop {
            let kept = self.home.last(self.waiting, &key, inclusive)?;
            let to = if inclusive { Bound::Included(&key[..]) } else { Bound::Excluded(&key[..]) };
            match self.changes.range::<[u8], _>((Bound::Unbounded, to)).next_back() {
                Some((changed, value)) if kept.as_ref().is_none_or(|(kept, _)| changed >= kept) => {
                    if let Some(value) = value {
                        return Ok(Some((changed.clone(), value.clone())));
                    }
                    (key, inclusive) = (changed.clone(), false);
                }
                _ => return Ok(kept),
            }
        }
    }

    /// The first item of this kind under `object` whose key ends in what is
    /// after `rest`, or in it if `inclusive`: that end, and its value.
    pub(super) fn next_of(&mut self, object: u64, kind: u8, rest: &[u8], inclusive: bool) -> Attempt<Option<Item>> {
        Ok(self.next(&key(object, kind, rest), inclusive)?.and_then(|item| of(item, object, kind)))
    }

    /// The last item of this kind under `object` whose key ends in `rest`,
    /// or in what is before it: that end, and its value.
    pub(super) fn last_of(&mut self, object: u64, kind: u8, rest: &[u8]) -> Attempt<Option<Item>> {
        Ok(self.last(&key(object, kind, rest), true)?.and_then(|item| of(item, object, kind)))
    }
}

/// An item with the end of its key alone, if it is of this kind and object.
fn of((key, value): Item, object: u64, kind: u8) -> Option<Item> {
    let (of, is, rest) = split(&key)?;
    (of == object && is == kind).then(|| (rest.to_vec(), value))
}
