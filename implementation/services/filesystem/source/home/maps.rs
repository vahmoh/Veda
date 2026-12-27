// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The maps of free space on the disk: a bitmap for each group of blocks,
//! and tables of the bitmaps, whose checksums the superblock has.
//!
//! They lie in one run of blocks, where each has two places. A commit
//! writes a map to the one that the last commit does not use, so that
//! saying what is free never needs a free block. A bitmap that was never
//! written has neither: all of its group is free.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::vec;
use alloc::vec::Vec;

use super::space::Space;
use super::{BLOCK, Page, TRANSFER, checksum, read_block, read_blocks, set, u16_at, u32_at, zeros};
use crate::slots::Disk;

/// Bytes of a bitmap's entry in its table: its CRC-32 (4), how many blocks
/// are free in it (2), and which place it is in (2).
const ENTRY: usize = 8;
/// Bitmaps in a table.
const TABLE: usize = BLOCK / ENTRY;

/// Where a map is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Place {
    /// Its CRC-32.
    pub sum: u32,
    /// Its first place or its second; 0 if it was never written.
    pub place: u16,
}

impl Place {
    /// The block it is in, of the two from `first` on.
    fn block(self, first: u64) -> u64 {
        first + u64::from(self.place) - 1
    }

    /// Moves it to its other place, with what is written there.
    fn change(&mut self, page: &Page) {
        *self = Place { sum: checksum(page), place: if self.place == 1 { 2 } else { 1 } };
    }
}

/// Where the maps are.
pub struct Maps {
    /// The first of their blocks.
    at: u64,
    tables: Vec<Place>,
    /// Each group's bitmap, and how many blocks it says are free.
    bitmaps: Vec<(Place, u16)>,
}

impl Maps {
    /// Tables for so many groups.
    pub fn tables_for(groups: u64) -> u64 {
        groups.div_ceil(TABLE as u64)
    }

    /// Maps never written, of `groups` groups, in the blocks from `at` on.
    pub fn new(at: u64, groups: u64) -> Maps {
        let tables = vec![Place::default(); Maps::tables_for(groups) as usize];
        Maps { at, tables, bitmaps: vec![(Place::default(), 0); groups as usize] }
    }

    pub fn at(&self) -> u64 {
        self.at
    }

    /// Blocks they take.
    pub fn len(&self) -> u64 {
        2 * (self.tables.len() + self.bitmaps.len()) as u64
    }

    /// Where the tables are.
    pub fn tables(&self) -> &[Place] {
        &self.tables
    }

    /// The first place of a table, and of a bitmap.
    fn table_at(&self, t: usize) -> u64 {
        self.at + 2 * t as u64
    }

    fn bitmap_at(&self, g: usize) -> u64 {
        self.at + 2 * (self.tables.len() + g) as u64
    }

    /// Writes the bitmaps that are out of date, and their tables, each to
    /// the place that the last commit does not use.
    pub fn write(&mut self, space: &Space, writes: &mut BTreeMap<u64, Rc<Page>>) {
        let mut tables = BTreeSet::new();
        for g in space.changed() {
            let (page, free) = space.bitmap(g);
            self.bitmaps[g].0.change(&page);
            self.bitmaps[g].1 = free;
            writes.insert(self.bitmaps[g].0.block(self.bitmap_at(g)), page);
            tables.insert(g / TABLE);
        }
        for t in tables {
            let mut page = zeros();
            let bytes = Rc::make_mut(&mut page);
            for (i, (map, free)) in self.bitmaps.iter().skip(t * TABLE).take(TABLE).enumerate() {
                set(bytes, ENTRY * i, &map.sum.to_le_bytes());
                set(bytes, ENTRY * i + 4, &free.to_le_bytes());
                set(bytes, ENTRY * i + 6, &map.place.to_le_bytes());
            }
            self.tables[t].change(&page);
            writes.insert(self.tables[t].block(self.table_at(t)), page);
        }
    }

    /// Reads the maps, which the tables at `tables` lead to, into `space`,
    /// of which nothing is known yet. False if one cannot be read, or is
    /// not what was written.
    pub fn read(&mut self, disk: &dyn Disk, tables: &[Place], space: &mut Space) -> bool {
        self.tables = tables.to_vec();
        for (t, table) in self.tables.iter().enumerate().filter(|(_, table)| table.place > 0) {
            let page = read_block(disk, table.block(self.table_at(t))).filter(|page| checksum(&page[..]) == table.sum);
            let Some(page) = page else { return false };
            for (i, (map, free)) in self.bitmaps.iter_mut().skip(t * TABLE).take(TABLE).enumerate() {
                *map = Place { sum: u32_at(&page[..], ENTRY * i), place: u16_at(&page[..], ENTRY * i + 6) };
                *free = u16_at(&page[..], ENTRY * i + 4);
                if map.place > 2 {
                    return false;
                }
            }
        }
        // Both places of several at once, a transfer's worth: they are
        // small, and one after another.
        const EACH: usize = TRANSFER / 2;
        for (first, maps) in (0..).step_by(EACH).zip(self.bitmaps.chunks(EACH)) {
            if maps.iter().all(|(map, _)| map.place == 0) {
                continue;
            }
            let pages = read_blocks(disk, self.bitmap_at(first), 2 * maps.len());
            for (i, (map, free)) in maps.iter().enumerate().filter(|(_, (map, _))| map.place > 0) {
                let page = pages.get(map.block(2 * i as u64) as usize).and_then(Option::as_ref);
                let page = page.filter(|page| checksum(&page[..]) == map.sum);
                if page.is_none_or(|page| space.load(first + i, page) != *free) {
                    return false;
                }
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/services/filesystem/home/maps/tests.rs"]
mod tests;
