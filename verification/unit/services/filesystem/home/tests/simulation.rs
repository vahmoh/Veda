// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Numbers at random, and a disk whose power can go.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::ops::Range;
use std::format;

use proto::fs::FsError;

use crate::home::{BLOCK, Home, Opened, Page, SECTORS, Step};
use crate::slots::{Disk, SECTOR};

/// Numbers at random, the same for the same seed (xorshift64).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        // Seeds that are close give numbers that are not.
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number under `n`, which is at least 1.
    pub fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 11) % n
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    pub fn bytes(&mut self, count: usize) -> Vec<u8> {
        let words = (0..count.div_ceil(8)).flat_map(|_| self.next().to_le_bytes());
        words.take(count).collect()
    }
}

/// A disk that keeps what it is given in a cache, until it is told to flush
/// it. It holds zeros where nothing was written.
#[derive(Clone, Default)]
pub struct SimulatedDisk {
    /// What is on it for good.
    pub kept: BTreeMap<u64, Rc<Page>>,
    /// What is in its cache alone.
    cached: BTreeMap<u64, Rc<Page>>,
    /// Blocks that it fails to read, until they are written again; and
    /// those that it fails to read once.
    pub failing: BTreeSet<u64>,
    pub failing_once: RefCell<BTreeSet<u64>>,
    /// How many blocks it was asked for.
    pub reads: Cell<usize>,
}

impl SimulatedDisk {
    pub fn page(&self, block: u64) -> Page {
        self.cached.get(&block).or_else(|| self.kept.get(&block)).map_or([0; BLOCK], |page| **page)
    }

    /// Writes a block. No write of anything else to it may be under way: a
    /// drive does those that it is given at once in any order.
    pub fn write(&mut self, block: u64, page: &Rc<Page>) -> Result<(), String> {
        self.failing.remove(&block);
        match self.cached.insert(block, page.clone()) {
            Some(other) if other != *page => Err(format!("two writes to block {block} are under way at once")),
            _ => Ok(()),
        }
    }

    /// Puts something else in a block, whatever was written.
    pub fn lose(&mut self, block: u64, page: Page) {
        self.cached.remove(&block);
        self.kept.insert(block, Rc::new(page));
    }

    pub fn apply(&mut self, step: &Step) -> Result<(), String> {
        match step {
            Step::Write(block, page) => self.write(*block, page)?,
            Step::Flush => self.kept.append(&mut self.cached),
        }
        Ok(())
    }

    /// What a flush that begins now is about: what the cache holds already.
    pub fn begin_flush(&self) -> BTreeMap<u64, Rc<Page>> {
        self.cached.clone()
    }

    /// The end of a flush: what it was about is on the disk for good, or if
    /// it failed, may be lost.
    pub fn end_flush(&mut self, about: BTreeMap<u64, Rc<Page>>, is_lost: impl Fn(u64) -> bool) {
        for (block, page) in about {
            if self.cached.get(&block).is_some_and(|cached| Rc::ptr_eq(cached, &page)) {
                self.cached.remove(&block);
            }
            if !is_lost(block) {
                self.kept.insert(block, page);
            }
        }
    }

    /// Blocks that hold nothing any more, which the disk was told: it gives
    /// anything at all for them.
    pub fn discard(&mut self, first: u64, count: u64) {
        (first..first + count).for_each(|block| self.lose(block, [0xDD; BLOCK]));
    }

    /// What it holds if its power goes now, and of its cache it had written
    /// all but this block.
    pub fn cut_without(&self, block: u64) -> SimulatedDisk {
        let mut kept = self.kept.clone();
        kept.extend(self.cached.iter().filter(|(at, _)| **at != block).map(|(&at, page)| (at, page.clone())));
        SimulatedDisk { kept, ..SimulatedDisk::default() }
    }

    /// What it holds if its power goes now: of each write in its cache all,
    /// nothing, or some sectors.
    pub fn cut(&self, rng: &mut Rng, percent: u64) -> SimulatedDisk {
        let mut kept = self.kept.clone();
        for (&block, page) in &self.cached {
            if !rng.chance(percent) {
                continue;
            }
            let mut torn = **page;
            if rng.chance(15) {
                let before = kept.get(&block).map_or([0; BLOCK], |page| **page);
                for (new, old) in torn.chunks_mut(SECTOR).zip(before.chunks(SECTOR)) {
                    if rng.chance(50) {
                        new.copy_from_slice(old);
                    }
                }
            }
            kept.insert(block, Rc::new(torn));
        }
        SimulatedDisk { kept, ..SimulatedDisk::default() }
    }

    /// All that it can hold if its power goes now: any of the writes in its
    /// cache, and of one that is there alone, any of its sectors.
    pub fn cuts(&self) -> Vec<SimulatedDisk> {
        let before = |block: u64| self.kept.get(&block).map_or([0; BLOCK], |page| **page);
        // What can be there or not: each time the block, and what is new.
        let mut parts: Vec<(u64, Range<usize>)> = self.cached.keys().map(|&block| (block, 0..BLOCK)).collect();
        if let [(block, _)] = parts[..] {
            parts = (0..SECTORS).map(|sector| (block, sector * SECTOR..(sector + 1) * SECTOR)).collect();
        }
        parts.retain(|(block, bytes)| self.cached[block][bytes.clone()] != before(*block)[bytes.clone()]);
        assert!(parts.len() <= 10, "{} writes at once are too many to try", parts.len());
        let cut = |written: usize| {
            let mut kept = self.kept.clone();
            for (_, (block, bytes)) in parts.iter().enumerate().filter(|(i, _)| written >> i & 1 == 1) {
                let mut page = kept.get(block).map_or([0; BLOCK], |page| **page);
                page[bytes.clone()].copy_from_slice(&self.cached[block][bytes.clone()]);
                kept.insert(*block, Rc::new(page));
            }
            SimulatedDisk { kept, ..SimulatedDisk::default() }
        };
        (0..1 << parts.len()).map(cut).collect()
    }
}

impl Disk for SimulatedDisk {
    fn read(&self, lba: u64, count: usize) -> Result<Vec<u8>, FsError> {
        let mut bytes = Vec::with_capacity(count * SECTOR);
        let end = lba + count as u64;
        for block in lba / SECTORS as u64..end.div_ceil(SECTORS as u64) {
            if self.failing.contains(&block) || self.failing_once.borrow_mut().remove(&block) {
                return Err(FsError::Io);
            }
            self.reads.set(self.reads.get() + 1);
            let first = lba.saturating_sub(block * SECTORS as u64) as usize;
            let last = (end - block * SECTORS as u64).min(SECTORS as u64) as usize;
            bytes.extend_from_slice(&self.page(block)[SECTOR * first..SECTOR * last]);
        }
        Ok(bytes)
    }

    fn write(&self, _: u64, _: Vec<u8>) -> Result<(), FsError> {
        Err(FsError::ReadOnly)
    }

    fn flush(&self) -> Result<(), FsError> {
        Err(FsError::ReadOnly)
    }
}

/// A new home of so many blocks on a disk of its own, already saved.
pub fn new_home(blocks: u64) -> (Home, SimulatedDisk) {
    let (mut home, steps) = Home::format_beside(0..0, blocks, 256, [1; 16], 0).unwrap();
    let mut disk = SimulatedDisk::default();
    steps.iter().for_each(|step| disk.apply(step).unwrap());
    save(&mut home, &mut disk);
    (home, disk)
}

/// Opens the home on a disk, and does what that asks for.
pub fn start(disk: &mut SimulatedDisk, blocks: u64) -> Opened {
    let found = Home::open(disk, blocks).unwrap();
    found.steps.iter().for_each(|step| disk.apply(step).unwrap());
    found
}

/// Saves what changed.
pub fn save(home: &mut Home, disk: &mut SimulatedDisk) {
    for step in home.seal(0).expect("no save is under way") {
        disk.apply(&step).unwrap();
    }
    home.durable();
}
