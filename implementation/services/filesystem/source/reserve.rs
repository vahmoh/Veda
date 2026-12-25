// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A second cache of the home disk, in memory that the kernel takes back
//! when it is needed for something else (`vmo_flags::DISCARDABLE`). So files
//! that were read stay in memory that would be idle, and no one has less of
//! it for that.
//!
//! Each block has one place where it can be. What was there before is lost.

use alloc::rc::Rc;
use alloc::vec::Vec;

use filesystem::home::{BLOCK, Page};
use filesystem::volume::Reserve;
use runtime::object::Vmo;

/// No block, and none has a checksum like that.
const NOTHING: (u64, u32) = (u64::MAX, 0);

pub struct Cache {
    memory: Vmo,
    /// The block that each place has, and its checksum.
    has: Vec<(u64, u32)>,
}

impl Cache {
    /// A cache of at most so many blocks; `None` if there is no memory for
    /// it.
    pub fn new(blocks: usize) -> Option<Cache> {
        if blocks == 0 {
            return None;
        }
        let memory = Vmo::create_with(blocks.checked_mul(BLOCK)?, abi::vmo_flags::DISCARDABLE).ok()?;
        let mut has = Vec::new();
        has.try_reserve_exact(blocks).ok()?;
        has.resize(blocks, NOTHING);
        Some(Cache { memory, has })
    }

    fn place(&self, block: u64) -> usize {
        (block % self.has.len() as u64) as usize
    }
}

impl Reserve for Cache {
    fn put(&mut self, block: u64, sum: u32, page: &Page) {
        let place = self.place(block);
        let is_there = self.memory.write(place * BLOCK, page).is_ok();
        self.has[place] = if is_there { (block, sum) } else { NOTHING };
    }

    fn get(&mut self, block: u64, sum: u32) -> Option<Rc<Page>> {
        let place = self.place(block);
        if self.has[place] != (block, sum) {
            return None;
        }
        let mut page = Rc::new([0; BLOCK]);
        // (It may have been taken back.)
        self.memory.read(place * BLOCK, Rc::get_mut(&mut page)?).ok()?;
        Some(page)
    }
}
