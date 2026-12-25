// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A save: what changed since the last one, written so that a power cut
//! leaves the home as it was before it or as it is after it.
//!
//! [`Home::seal`] ends the generation being made and gives the steps that
//! put it on the disk. Changes made meanwhile are of the next one. Once the
//! steps are done, [`Home::durable`] is told. If one fails, be it a flush,
//! they are all run again, which does no harm: they write the same to the
//! same places.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec::Vec;

use proto::fs::FsError;

use super::superblock::{Superblock, guard};
use super::{Home, Page, Pointer, node};

/// A step of what is written, each done after those before it. Writes
/// between two flushes may be under way together.
#[derive(Clone)]
pub enum Step {
    /// Writes a block.
    Write(u64, Rc<Page>),
    /// Makes what was written durable.
    Flush,
}

impl Home {
    /// Whether anything changed since the last commit.
    pub fn is_changed(&self) -> bool {
        self.changed
    }

    /// The number of the save that will have what changed since the last
    /// one was begun.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Blocks of contents that wait to be written.
    pub fn unwritten(&self) -> usize {
        self.unwritten.len()
    }

    /// Blocks that cannot leave memory yet: those, the nodes made since the
    /// last save, and what is on its way to the disk.
    pub fn stuck(&self) -> usize {
        self.cache.count_unwritten()
    }

    /// Up to `most` blocks of contents to write before their commit, for
    /// when much waits: no commit uses the blocks they go to yet. Each has
    /// to be written before the next commit's first flush, and may leave
    /// memory once the home is told of it ([`wrote`](Self::wrote)). What it
    /// is not told of goes with that commit again.
    pub fn early(&mut self, most: usize) -> Vec<(u64, Rc<Page>)> {
        let mut writes = Vec::new();
        while !self.read_only
            && writes.len() < most
            && let Some(block) = self.unwritten.pop_first()
        {
            self.space.settle(block, 1);
            self.early.insert(block);
            writes.extend(self.cache.page(block).map(|page| (block, page.clone())));
        }
        writes
    }

    /// A block given out [early](Self::early) is on the disk for good: it
    /// was written, and the disk flushed after that. (Before, it may be in
    /// the drive's cache alone, which a flush that fails may lose.)
    pub fn wrote(&mut self, block: u64) {
        // One that a commit had since may be another's by now.
        if self.early.remove(&block) {
            self.cache.wrote(block);
        }
    }

    /// Has the blocks leave memory that need not stay, after some were
    /// [written](Self::wrote).
    pub fn trim_cache(&mut self) {
        self.cache.trim();
    }

    /// Ends the generation being made: the steps that put it on the disk.
    /// `None` while the commit before it is under way, or if the home is
    /// not to be written.
    pub fn seal(&mut self, now: i64) -> Option<Vec<Step>> {
        if self.read_only || self.sealed.is_some() {
            return None;
        }
        let mut writes = BTreeMap::new();
        match self.finish(self.root, self.level, &mut writes) {
            Ok(root) => self.root = root,
            Err(_) => {
                self.spoil();
                return None;
            }
        }
        self.unwritten.append(&mut self.early);
        for block in core::mem::take(&mut self.unwritten) {
            writes.extend(self.cache.page(block).map(|page| (block, page.clone())));
        }
        self.sealed = Some(writes.keys().copied().collect());
        self.maps.write(&self.space, &mut writes);
        self.space.seal();
        let superblock = Superblock {
            generation: self.generation,
            blocks: self.blocks,
            id: self.id,
            lock: self.lock,
            time: now,
            next_object: self.next_object,
            root: self.root,
            level: self.level,
            maps_at: self.maps.at(),
            group: self.space.size(),
            tables: self.maps.tables().to_vec(),
        };
        let place = if self.last_is_next { self.blocks - 1 } else { 0 };
        let mut steps: Vec<Step> = writes.into_iter().map(|(block, page)| Step::Write(block, page)).collect();
        steps.extend([Step::Flush, Step::Write(place, superblock.page()), Step::Flush]);
        if !self.guarded {
            // From here on the disk holds a home, and nothing else.
            steps.extend([Step::Write(1, guard(self.blocks)), Step::Flush]);
            self.guarded = true;
        }
        self.last_is_next = !self.last_is_next;
        self.changed = false;
        self.generation += 1;
        Some(steps)
    }

    /// The commit under way is on the disk. If the drive is to be told what
    /// is free ([`set_trim`](Self::set_trim)), the runs of blocks that are
    /// now: no one takes them until it knows ([`trimmed`](Self::trimmed)).
    pub fn durable(&mut self) -> Vec<(u64, u64)> {
        let Some(blocks) = self.sealed.take() else { return Vec::new() };
        blocks.into_iter().for_each(|block| self.cache.wrote(block));
        self.cache.trim();
        // This commit was the generation before the one being made. What
        // the commit before it let go, neither of the two uses.
        self.space.release(self.generation - 2, self.trim)
    }

    /// Has the drive told of runs of so many free blocks and more.
    pub fn set_trim(&mut self, least: u64) {
        self.trim = least;
    }

    /// The drive knows that these blocks are free: they can be taken.
    pub fn trimmed(&mut self, start: u64, count: u64) {
        self.space.allow(start, count);
    }

    /// Gives every node this generation made its checksum, from `pointer`
    /// down, and adds it to what is written: the pointer as it is then.
    fn finish(
        &mut self,
        pointer: Pointer,
        level: u8,
        writes: &mut BTreeMap<u64, Rc<Page>>,
    ) -> Result<Pointer, FsError> {
        if pointer.generation != self.generation {
            return Ok(pointer);
        }
        if level > 0 {
            for i in 0..node::count(self.made_mut(pointer)?) {
                let below = node::pointer(self.made_mut(pointer)?, i);
                if below.generation == self.generation {
                    let below = self.finish(below, level - 1, writes)?;
                    node::value_mut(self.made_mut(pointer)?, i).copy_from_slice(&below.bytes());
                }
            }
        }
        let (page, sum) = self.cache.finish(pointer.block).ok_or(FsError::Io)?;
        writes.insert(pointer.block, page);
        Ok(Pointer { sum, ..pointer })
    }
}
