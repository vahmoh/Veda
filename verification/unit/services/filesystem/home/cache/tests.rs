// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::home::cache`.

use super::*;
use crate::home::BLOCK;

impl Cache {
    /// The blocks that the disk does not have yet.
    pub fn unwritten(&self) -> impl Iterator<Item = u64> + '_ {
        self.entries.iter().filter(|(_, entry)| entry.is_unwritten).map(|(&block, _)| block)
    }
}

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
    assert!(left.iter().all(|(block, sum, page)| *sum == contents(*block as u8).1.sum && checksum(&page[..]) == *sum));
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
