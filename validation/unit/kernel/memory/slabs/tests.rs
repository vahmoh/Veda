// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `kernel::memory::slabs`.

use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::collections::BTreeSet;
use std::vec;
use std::vec::Vec;

use super::*;

/// A random number generator for the tests (xorshift64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 11) as usize % n
    }
}

/// Pages for the tests: memory of their own, given in a random order as
/// a frame allocator's are, at most `limit` out at once. It scribbles
/// over each page it gives, as a page given back and taken again may
/// hold anything, and refuses one back that it did not give.
struct Arena {
    base: *mut u8,
    len: usize,
    free: Vec<usize>,
    out: Vec<bool>,
    limit: usize,
}

impl Arena {
    fn new(len: usize, seed: u64) -> Arena {
        // SAFETY: a layout of a non-zero size.
        let base = unsafe { alloc_zeroed(Layout::from_size_align(len * PAGE, PAGE).unwrap()) };
        assert!(!base.is_null());
        let mut free: Vec<usize> = (0..len).collect();
        let mut rng = Rng(seed);
        for i in (1..len).rev() {
            free.swap(i, rng.below(i + 1));
        }
        Arena { base, len, free, out: vec![false; len], limit: len }
    }

    fn table(&self) -> Vec<usize> {
        vec![0; Slabs::table_len(self.len)]
    }

    fn base(&self) -> usize {
        self.base as usize
    }

    fn out(&self) -> usize {
        self.len - self.free.len()
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        // SAFETY: as allocated.
        unsafe { dealloc(self.base, Layout::from_size_align(self.len * PAGE, PAGE).unwrap()) };
    }
}

impl Pages for Arena {
    fn take(&mut self) -> Option<NonNull<u8>> {
        if self.out() == self.limit {
            return None;
        }
        let i = self.free.pop()?;
        self.out[i] = true;
        // SAFETY: page `i` of the arena.
        let page = unsafe { self.base.add(i * PAGE) };
        // SAFETY: as above.
        unsafe { core::ptr::write_bytes(page, 0xa5, PAGE) };
        NonNull::new(page)
    }

    fn give(&mut self, page: NonNull<u8>) {
        let at = page.as_ptr() as usize - self.base();
        let i = at / PAGE;
        assert!(at.is_multiple_of(PAGE) && i < self.len && self.out[i], "a page given back that was not given");
        self.out[i] = false;
        self.free.push(i);
    }
}

/// A live block: where, its class, how much of it is filled, with what.
#[derive(Clone, Copy)]
struct Live {
    at: NonNull<u8>,
    class: usize,
    len: usize,
    fill: u8,
}

impl Live {
    fn fill(at: NonNull<u8>, class: usize, len: usize, fill: u8) -> Live {
        // SAFETY: a block of `CLASSES[class]` bytes, at least `len`.
        unsafe { core::ptr::write_bytes(at.as_ptr(), fill, len) };
        Live { at, class, len, fill }
    }

    fn intact(&self) -> bool {
        // SAFETY: as filled.
        unsafe { core::slice::from_raw_parts(self.at.as_ptr(), self.len) }.iter().all(|&b| b == self.fill)
    }
}

#[test]
fn a_class_is_the_first_whose_blocks_hold_and_align() {
    for size in 0..=4200 {
        for align in (0..13).map(|b| 1usize << b) {
            // As the kernel's heap found it before, a class at a time.
            let slowly = CLASSES.iter().position(|&c| c >= size.max(align).max(1));
            assert_eq!(class(size, align), slowly, "{size} bytes aligned to {align}");
        }
    }
    assert_eq!(class(usize::MAX, 1), None);
}

#[test]
fn blocks_are_aligned_apart_and_kept() {
    let mut arena = Arena::new(256, 1);
    let mut table = arena.table();
    let mut slabs = Slabs::new(arena.base(), &mut table);
    for (class, &size) in CLASSES.iter().enumerate() {
        let count = 3 * PAGE / size + 1;
        let mut live = Vec::new();
        let mut starts = BTreeSet::new();
        for i in 0..count {
            let at = slabs.alloc(class, &mut arena).unwrap();
            assert!((at.as_ptr() as usize).is_multiple_of(size), "a block of {size} bytes is not aligned to it");
            assert!(starts.insert(at.as_ptr() as usize), "a block given twice");
            live.push(Live::fill(at, class, size, i as u8));
        }
        slabs.check().unwrap();
        assert!(live.iter().all(Live::intact), "a block of {size} bytes was overwritten");
        for b in live {
            // SAFETY: a block in use, given back once.
            unsafe { slabs.free(b.at, b.class, &mut arena) };
        }
        slabs.check().unwrap();
    }
    // Each class keeps a slab, its blocks all free.
    assert_eq!(slabs.slabs, CLASSES.len());
    assert_eq!(arena.out(), slabs.pages());
}

#[test]
fn empty_slabs_go_back_but_one_of_each_class() {
    let mut arena = Arena::new(64, 2);
    let mut table = arena.table();
    let mut slabs = Slabs::new(arena.base(), &mut table);
    let class = class(256, 8).unwrap();
    let per_slab = PAGE / 256;
    let blocks: Vec<_> = (0..10 * per_slab).map(|_| slabs.alloc(class, &mut arena).unwrap()).collect();
    assert_eq!(slabs.pages(), 10 + 1);
    for at in blocks {
        // SAFETY: a block in use, given back once.
        unsafe { slabs.free(at, class, &mut arena) };
    }
    slabs.check().unwrap();
    assert_eq!((slabs.slabs, slabs.pages(), arena.out()), (1, 2, 2), "all but a spare slab went back");
    // The spare gives the next blocks, without a page more.
    let again: Vec<_> = (0..per_slab).map(|_| slabs.alloc(class, &mut arena).unwrap()).collect();
    assert_eq!(arena.out(), 2);
    let more = slabs.alloc(class, &mut arena).unwrap();
    assert_eq!(slabs.slabs, 2);
    slabs.check().unwrap();
    for at in again.into_iter().chain([more]) {
        // SAFETY: a block in use, given back once.
        unsafe { slabs.free(at, class, &mut arena) };
    }
    assert_eq!(slabs.slabs, 1);
    slabs.check().unwrap();
}

#[test]
fn a_block_freed_from_a_full_slab_is_the_next_given() {
    let mut arena = Arena::new(16, 3);
    let mut table = arena.table();
    let mut slabs = Slabs::new(arena.base(), &mut table);
    let class = CLASSES.len() - 1;
    let blocks: Vec<_> = (0..6).map(|_| slabs.alloc(class, &mut arena).unwrap()).collect();
    // Three full slabs: one gets its first block back.
    // SAFETY: a block in use, given back once.
    unsafe { slabs.free(blocks[2], class, &mut arena) };
    slabs.check().unwrap();
    assert_eq!(slabs.alloc(class, &mut arena), Some(blocks[2]));
    assert_eq!(slabs.slabs, 3);
}

#[test]
fn a_burst_goes_back_whatever_lived_beside_it() {
    let mut arena = Arena::new(4096, 4);
    let mut table = arena.table();
    let mut slabs = Slabs::new(arena.base(), &mut table);
    let mut rng = Rng(5);
    let (mut kept, mut burst) = (Vec::new(), Vec::new());
    for i in 0..40_000 {
        let class = 3 + rng.below(3);
        let at = slabs.alloc(class, &mut arena).unwrap();
        let b = Live::fill(at, class, CLASSES[class], i as u8);
        match i % 1000 {
            0 => kept.push(b),
            _ => burst.push(b),
        }
    }
    let grown = slabs.pages();
    for b in burst {
        assert!(b.intact());
        // SAFETY: a block in use, given back once.
        unsafe { slabs.free(b.at, b.class, &mut arena) };
    }
    slabs.check().unwrap();
    assert!(kept.iter().all(Live::intact));
    // What is left: the slabs of the blocks kept, a spare of each class,
    // and their pages of entries.
    let page = |at: usize| (at - arena.base()) / PAGE;
    let holding: BTreeSet<_> = kept.iter().map(|b| page(b.at.as_ptr() as usize)).collect();
    let spares: BTreeSet<_> = slabs.classes.iter().filter(|c| c.spare != NONE).map(|c| c.spare as usize).collect();
    assert_eq!(spares.len(), 3);
    assert!(holding.is_disjoint(&spares));
    assert_eq!(slabs.slabs, holding.len() + spares.len(), "slabs left of {grown} pages");
    let groups: BTreeSet<_> = holding.union(&spares).map(|s| s / PER_PAGE).collect();
    assert_eq!(slabs.entries, groups.len());
    assert_eq!(arena.out(), slabs.pages());
    for b in kept {
        // SAFETY: a block in use, given back once.
        unsafe { slabs.free(b.at, b.class, &mut arena) };
    }
    assert_eq!(slabs.slabs, 3);
    slabs.check().unwrap();
}

#[test]
fn no_page_for_a_slab_changes_nothing() {
    let mut arena = Arena::new(16, 6);
    let mut table = arena.table();
    let mut slabs = Slabs::new(arena.base(), &mut table);
    // A slab needs its page and a page of entries.
    arena.limit = 1;
    assert_eq!(slabs.alloc(0, &mut arena), None);
    slabs.check().unwrap();
    assert_eq!((slabs.pages(), arena.out()), (0, 0));
    arena.limit = 2;
    let blocks: Vec<_> = (0..PAGE / 16).map(|_| slabs.alloc(0, &mut arena).unwrap()).collect();
    assert_eq!(slabs.alloc(0, &mut arena), None, "the slab is full and there is no page for another");
    slabs.check().unwrap();
    arena.limit = 3;
    let more = slabs.alloc(0, &mut arena).unwrap();
    assert!(!blocks.contains(&more));
    for at in blocks.into_iter().chain([more]) {
        // SAFETY: a block in use, given back once.
        unsafe { slabs.free(at, 0, &mut arena) };
    }
    slabs.check().unwrap();
    assert_eq!((slabs.pages(), arena.out()), (2, 2));
}

#[test]
fn pages_of_entries_go_back_with_their_last_slab() {
    // Pages given in a random order: slabs far apart, with entries in
    // pages of their own.
    let mut arena = Arena::new(2048, 7);
    let mut table = arena.table();
    let mut slabs = Slabs::new(arena.base(), &mut table);
    let blocks: Vec<_> = (0..200).map(|_| slabs.alloc(7, &mut arena).unwrap()).collect();
    assert_eq!(slabs.slabs, 100);
    assert_eq!(slabs.entries, Slabs::table_len(arena.len), "slabs among each 256 pages");
    for at in blocks {
        // SAFETY: a block in use, given back once.
        unsafe { slabs.free(at, 7, &mut arena) };
    }
    slabs.check().unwrap();
    assert_eq!((slabs.slabs, slabs.entries, arena.out()), (1, 1, 2));
}

#[test]
fn randomized_stress() {
    // Smaller than what the phases that fill it would take.
    let mut arena = Arena::new(640, 8);
    let mut table = arena.table();
    let mut slabs = Slabs::new(arena.base(), &mut table);
    let mut rng = Rng(0x5eed_cafe);
    let mut live: Vec<Live> = Vec::new();
    let (mut fill, mut most, mut full) = (0u8, 0, 0);
    for step in 0..200_000 {
        fill = fill.wrapping_add(1);
        // Phases that fill memory, and phases that mostly empty it.
        let frees = if (step / 20_000) % 2 == 0 { 4 } else { 6 };
        if rng.below(10) < frees && !live.is_empty() {
            let b = live.swap_remove(rng.below(live.len()));
            assert!(b.intact(), "a block was overwritten (step {step})");
            // SAFETY: a block in use, given back once.
            unsafe { slabs.free(b.at, b.class, &mut arena) };
        } else {
            let size = rng.below(2048) + 1;
            let align = 1 << rng.below(8);
            let class = class(size, align).unwrap();
            match slabs.alloc(class, &mut arena) {
                Some(at) => {
                    assert!((at.as_ptr() as usize).is_multiple_of(align));
                    live.push(Live::fill(at, class, size, fill));
                }
                None => full += 1,
            }
        }
        most = most.max(slabs.pages());
        if step % 997 == 0 {
            slabs.check().unwrap();
            assert_eq!(arena.out(), slabs.pages());
        }
    }
    assert!(full > 0 && most <= arena.len, "memory never ran out");
    for b in live {
        assert!(b.intact());
        // SAFETY: a block in use, given back once.
        unsafe { slabs.free(b.at, b.class, &mut arena) };
    }
    slabs.check().unwrap();
    // A spare for each class, and their pages of entries.
    assert!(slabs.slabs <= CLASSES.len() && slabs.pages() <= 2 * CLASSES.len());
    assert_eq!(arena.out(), slabs.pages());
}
