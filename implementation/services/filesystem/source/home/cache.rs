// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks in memory: all that the disk does not have yet, and of the
//! others those that were used lately.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec::Vec;

use super::{Page, Pointer, checksum, node};

/// A block to read, and what it has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wanted {
    block: u64,
    sum: u32,
    /// A node's level, and the generation that wrote it; `None` for a
    /// file's contents.
    node: Option<(u8, u64)>,
}

impl Wanted {
    pub(super) fn node(pointer: Pointer, level: u8) -> Wanted {
        Wanted { block: pointer.block, sum: pointer.sum, node: Some((level, pointer.generation)) }
    }

    pub(super) fn contents(block: u64, sum: u32) -> Wanted {
        Wanted { block, sum, node: None }
    }

    /// Where it is.
    pub fn block(&self) -> u64 {
        self.block
    }

    /// The checksum of what is to be there.
    pub fn sum(&self) -> u32 {
        self.sum
    }

    /// Whether this is what was read.
    pub fn is(&self, page: &Page) -> bool {
        checksum(page) == self.sum && self.is_shaped(page)
    }

    /// Whether this is a node, if one is wanted.
    fn is_shaped(&self, page: &Page) -> bool {
        self.node.is_none_or(|(level, generation)| node::is_valid(page, level, generation, self.block))
    }
}

struct Entry {
    page: Rc<Page>,
    /// Its CRC-32; `None` while it is a node that may still change.
    sum: Option<u32>,
    /// It was found to be a node, or made as one.
    is_node: bool,
    /// The disk does not have it yet.
    is_unwritten: bool,
    /// Used since the hand last came by.
    is_used: bool,
}

/// The blocks in memory.
pub struct Cache {
    entries: BTreeMap<u64, Entry>,
    /// Those that the disk has too.
    clean: usize,
    /// How many of those stay.
    limit: usize,
    /// Blocks leave as on a clock: a hand goes round, and takes those not
    /// used since it last came by. It goes on from this block.
    hand: u64,
    /// Those that left, with their checksums, if someone wants them.
    left: Option<Vec<Left>>,
}

/// A block that left memory, its bytes and their checksum.
pub type Left = (u64, u32, Rc<Page>);

impl Cache {
    pub fn new(limit: usize) -> Cache {
        Cache { entries: BTreeMap::new(), clean: 0, limit, hand: 0, left: None }
    }

    /// Has the blocks that leave kept, for [`take_left`](Self::take_left).
    pub fn keep_left(&mut self) {
        self.left = Some(Vec::new());
    }

    /// The blocks that left since this was last asked.
    pub fn take_left(&mut self) -> Vec<Left> {
        self.left.as_mut().map(core::mem::take).unwrap_or_default()
    }

    /// How many blocks the disk does not have yet.
    pub fn count_unwritten(&self) -> usize {
        self.entries.len() - self.clean
    }

    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }

    /// What is wanted, if it is here.
    pub fn get(&mut self, wanted: &Wanted) -> Option<Rc<Page>> {
        let entry = self.entries.get_mut(&wanted.block)?;
        let fits = match wanted.node {
            None => entry.sum == Some(wanted.sum),
            Some((level, generation)) => {
                entry.is_node
                    && node::level(&entry.page) == level
                    && node::generation(&entry.page) == generation
                    && entry.sum.is_none_or(|sum| sum == wanted.sum)
            }
        };
        if !fits {
            return None;
        }
        entry.is_used = true;
        Some(entry.page.clone())
    }

    /// Whether `block` is here and not on the disk yet.
    pub fn is_unwritten(&self, block: u64) -> bool {
        self.entries.get(&block).is_some_and(|entry| entry.is_unwritten)
    }

    /// Adds what was read from the disk.
    pub fn add_read(&mut self, wanted: &Wanted, page: Rc<Page>) {
        self.add(
            wanted.block,
            Entry { page, sum: Some(wanted.sum), is_node: wanted.node.is_some(), is_unwritten: false, is_used: true },
        );
    }

    /// Adds a node that is being made.
    pub fn add_node(&mut self, block: u64, page: Rc<Page>) {
        self.add(block, Entry { page, sum: None, is_node: true, is_unwritten: true, is_used: true });
    }

    /// Adds contents that are to be written.
    pub fn add_contents(&mut self, block: u64, page: Rc<Page>, sum: u32) {
        self.add(block, Entry { page, sum: Some(sum), is_node: false, is_unwritten: true, is_used: true });
    }

    fn add(&mut self, block: u64, entry: Entry) {
        self.remove(block);
        self.clean += usize::from(!entry.is_unwritten);
        self.entries.insert(block, entry);
    }

    /// Drops a block, whose contents mean nothing any more.
    pub fn remove(&mut self, block: u64) {
        if let Some(entry) = self.entries.remove(&block) {
            self.clean -= usize::from(!entry.is_unwritten);
        }
    }

    /// What is in `block`, which is known to be here.
    pub fn page(&self, block: u64) -> Option<&Rc<Page>> {
        self.entries.get(&block).map(|entry| &entry.page)
    }

    /// The node being made in `block`, to change.
    pub fn made_mut(&mut self, block: u64) -> Option<&mut Page> {
        let entry = self.entries.get_mut(&block).filter(|entry| entry.sum.is_none())?;
        Some(Rc::make_mut(&mut entry.page))
    }

    /// The node in `block` changes no more: its checksum, for what points
    /// to it.
    pub fn finish(&mut self, block: u64) -> Option<(Rc<Page>, u32)> {
        let entry = self.entries.get_mut(&block)?;
        let sum = checksum(&entry.page[..]);
        entry.sum = Some(sum);
        Some((entry.page.clone(), sum))
    }

    /// The disk has `block` now.
    pub fn wrote(&mut self, block: u64) {
        if let Some(entry) = self.entries.get_mut(&block).filter(|entry| entry.is_unwritten) {
            entry.is_unwritten = false;
            self.clean += 1;
        }
    }

    /// The blocks that the disk does not have yet.
    #[cfg(test)]
    pub fn unwritten(&self) -> impl Iterator<Item = u64> + '_ {
        self.entries.iter().filter(|(_, entry)| entry.is_unwritten).map(|(&block, _)| block)
    }

    /// Lets blocks go until no more than the limit stay, besides those that
    /// the disk does not have.
    pub fn trim(&mut self) {
        // By its second time round the hand has taken every mark off.
        let mut steps = 2 * self.entries.len() + 2;
        while self.clean > self.limit && steps > 0 {
            steps -= 1;
            let Some((&block, entry)) = self.entries.range_mut(self.hand..).next() else {
                self.hand = 0;
                continue;
            };
            self.hand = block + 1;
            if entry.is_unwritten {
                continue;
            }
            if entry.is_used {
                entry.is_used = false;
                continue;
            }
            if let (Some(left), Some(sum)) = (&mut self.left, entry.sum) {
                left.push((block, sum, entry.page.clone()));
            }
            self.remove(block);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::BLOCK;

    fn contents(byte: u8) -> (Rc<Page>, Wanted) {
        let page = [byte; BLOCK];
        (Rc::new(page), Wanted::contents(byte.into(), checksum(&page)))
    }

    #[test]
    fn what_is_not_on_the_disk_stays() {
        let mut cache = Cache::new(3);
        for byte in 0..20 {
            let (page, wanted) = contents(byte);
            assert!(wanted.is(&page));
            if byte < 10 {
                cache.add_contents(byte.into(), page, wanted.sum);
            } else {
                cache.add_read(&wanted, page);
            }
        }
        cache.trim();
        let here = |cache: &mut Cache| (0..20).filter(|&byte| cache.get(&contents(byte).1).is_some()).count();
        assert_eq!((here(&mut cache), cache.clean), (13, 3));
        // Written, they are as the others.
        (0..10).for_each(|block| cache.wrote(block));
        cache.wrote(0);
        assert_eq!((cache.clean, cache.count_unwritten()), (13, 0));
        cache.keep_left();
        cache.trim();
        assert_eq!((here(&mut cache), cache.clean), (3, 3));
        // Those that left are given to who asked for them, once.
        let left = cache.take_left();
        assert_eq!((left.len(), cache.take_left().len()), (10, 0));
        assert!(
            left.iter().all(|(block, sum, page)| *sum == contents(*block as u8).1.sum && checksum(&page[..]) == *sum)
        );
    }

    /// A block that is used again and again seldom has to be read again, as
    /// many others pass through.
    #[test]
    fn what_is_used_stays_longer() {
        let mut cache = Cache::new(16);
        let (page, often) = contents(0);
        let mut reads = 0;
        for block in 1..2_000 {
            cache.add_read(&Wanted::contents(block, often.sum), page.clone());
            cache.trim();
            assert!(cache.clean <= 16);
            if cache.get(&often).is_none() {
                cache.add_read(&often, page.clone());
                reads += 1;
            }
        }
        assert!(reads < 10, "read {reads} times");
    }

    /// One block's bytes are not taken for another's that was there before,
    /// nor contents for a node.
    #[test]
    fn only_what_is_wanted_is_given() {
        let mut cache = Cache::new(8);
        let mut page = [0; BLOCK];
        node::clear(&mut page, 1, 5, 9);
        assert!(node::push(&mut page, b"", &Pointer { block: 3, generation: 4, sum: 0 }.bytes()));
        let pointer = Pointer { block: 9, generation: 5, sum: checksum(&page) };
        let (as_node, as_contents) = (Wanted::node(pointer, 1), Wanted::contents(9, pointer.sum));
        assert!(as_node.is(&page) && !Wanted::node(pointer, 0).is(&page));

        cache.add_read(&as_contents, Rc::new(page));
        assert!(cache.get(&as_contents).is_some() && cache.get(&as_node).is_none());
        // Read as a node, it is both.
        cache.add_read(&as_node, Rc::new(page));
        assert!(cache.get(&as_contents).is_some() && cache.get(&as_node).is_some());
        assert!(cache.get(&Wanted::node(Pointer { generation: 4, ..pointer }, 1)).is_none());
        assert!(cache.get(&Wanted::node(Pointer { sum: 1, ..pointer }, 1)).is_none());
        assert!(cache.get(&Wanted::contents(9, 1)).is_none());
        assert_eq!(cache.clean, 1);
    }
}
