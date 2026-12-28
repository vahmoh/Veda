// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `kernel::memory::frames::discardable`.

use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::collections::{BTreeMap, BTreeSet};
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

    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 11) % n
    }
}

/// Frames for the tests: memory of their own, given in a random order.
/// It scribbles over each as it goes out and as it comes back, and
/// refuses one that is not out.
struct Arena {
    base: *mut u8,
    free: Vec<u64>,
    out: Vec<bool>,
}

impl Arena {
    fn new(frames: usize, seed: u64) -> Arena {
        // SAFETY: a layout of a non-zero size.
        let base = unsafe { alloc_zeroed(Layout::from_size_align(frames * PAGE, PAGE).unwrap()) };
        assert!(!base.is_null());
        let mut free: Vec<u64> = (0..frames as u64).collect();
        let mut rng = Rng(seed);
        for i in (1..frames).rev() {
            free.swap(i, rng.below(i as u64 + 1) as usize);
        }
        Arena { base, free, out: vec![false; frames] }
    }

    fn table(&self) -> Vec<u64> {
        vec![0; Discardable::table_len(self.out.len() as u64)]
    }

    fn out(&self) -> u64 {
        (self.out.len() - self.free.len()) as u64
    }

    fn words(&mut self, frame: u64) -> &mut [u64] {
        // SAFETY: a frame of the arena, lent while the arena is.
        unsafe { core::slice::from_raw_parts_mut(self.base.add(frame as usize * PAGE) as *mut u64, PAGE / 8) }
    }

    fn take(&mut self) -> Option<u64> {
        let frame = self.free.pop()?;
        self.out[frame as usize] = true;
        self.words(frame).fill(0xa5a5_a5a5_a5a5_a5a5);
        Some(frame)
    }

    fn give(&mut self, frame: u64) {
        assert!(self.out[frame as usize], "frame {frame} is freed twice");
        self.out[frame as usize] = false;
        self.words(frame).fill(0x5a5a_5a5a_5a5a_5a5a);
        self.free.push(frame);
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        // SAFETY: as allocated.
        unsafe { dealloc(self.base, Layout::from_size_align(self.out.len() * PAGE, PAGE).unwrap()) };
    }
}

/// The structure under test, and beside it what it should hold.
struct Pair<'a> {
    arena: Arena,
    pages: Discardable<'a>,
    /// Never more than at first: they stay where they are.
    objects: Vec<Object>,
    /// When each page there was last written, and what: the pages by
    /// their objects and numbers, and by age.
    written: BTreeMap<(usize, u64), u64>,
    by_age: BTreeMap<u64, (usize, u64)>,
    clock: u64,
}

impl<'a> Pair<'a> {
    /// Objects with room for `sizes` pages, among the frames of
    /// `arena`, whose table is `chunks`.
    fn new(arena: Arena, chunks: &'a mut [u64], sizes: &[u64]) -> Pair<'a> {
        // SAFETY: the arena's frames are where it says, and given out
        // once.
        let pages = unsafe { Discardable::new(arena.base as usize, chunks) };
        let objects = sizes.iter().map(|&n| Object::new(n)).collect();
        Pair { arena, pages, objects, written: BTreeMap::new(), by_age: BTreeMap::new(), clock: 0 }
    }

    /// Writes page `page` of object `o`, in place if it is there, as the
    /// kernel does: pages are taken back for the frames it needs.
    fn write(&mut self, o: usize, page: u64) {
        self.clock += 1;
        let frame = match self.pages.find(&self.objects[o], page) {
            Some(frame) => {
                self.pages.renew(frame);
                frame
            }
            None => {
                let frame = self.frame();
                let mut spare = Spare::default();
                loop {
                    // SAFETY: the objects stay where they are, and the
                    // frames are the arena's.
                    match unsafe { self.pages.insert(&self.objects[o], page, frame, &mut spare) } {
                        Ok(()) => break,
                        Err(more) => {
                            assert!(more > 0);
                            let more = self.frame();
                            spare.give(more);
                        }
                    }
                }
                while let Some(frame) = spare.take() {
                    self.arena.give(frame);
                }
                frame
            }
        };
        let stamp = self.clock;
        self.arena.words(frame).fill(stamp);
        if let Some(before) = self.written.insert((o, page), stamp) {
            self.by_age.remove(&before);
        }
        self.by_age.insert(stamp, (o, page));
    }

    /// A free frame, the oldest pages taken back until there is one.
    fn frame(&mut self) -> u64 {
        loop {
            if let Some(frame) = self.arena.take() {
                return frame;
            }
            assert!(self.take_oldest(), "no page is left to take back");
        }
    }

    /// Takes the oldest page back, which must be the one written
    /// longest ago.
    fn take_oldest(&mut self) -> bool {
        let expected = self.by_age.pop_first();
        if let Some((_, page)) = expected {
            self.written.remove(&page);
        }
        let taken = self.pages.take_oldest(&mut |f| self.arena.give(f));
        assert_eq!(taken, expected.is_some());
        if let Some((_, (o, page))) = expected {
            assert_eq!(self.pages.find(&self.objects[o], page), None, "another page than the oldest was taken");
        }
        taken
    }

    /// Whether page `page` of object `o` is there or not as it should
    /// be, and holds what was written to it last.
    fn verify(&mut self, o: usize, page: u64) {
        let expected = self.written.get(&(o, page)).copied();
        let found = self.pages.find(&self.objects[o], page);
        assert_eq!(found.is_some(), expected.is_some(), "page {page} of object {o}");
        if let (Some(frame), Some(stamp)) = (found, expected) {
            assert!(self.arena.words(frame).iter().all(|&w| w == stamp), "page {page} of object {o} was changed");
        }
    }

    /// Verifies every page, the tables, the records and the list.
    fn check(&mut self) {
        let mut kept = BTreeSet::new();
        let mut pages = BTreeMap::new();
        for (o, object) in self.objects.iter().enumerate() {
            let mut found = Vec::new();
            self.walk(object.root.load(Ordering::Relaxed), object.levels, 0, &mut kept, &mut found);
            assert_eq!(found.len() as u64, object.held(), "how many pages object {o} says it has");
            pages.extend(found.into_iter().map(|(page, frame)| (frame, (o, page))));
        }
        assert_eq!(pages.values().copied().collect::<BTreeSet<_>>(), self.written.keys().copied().collect());
        let mut records = 0;
        for (c, &word) in self.pages.chunks.iter().enumerate().filter(|(_, w)| **w != 0) {
            assert!(kept.insert(word >> COUNT_BITS), "a frame is kept twice");
            let first = c as u64 * RECORDS;
            let used = (first..first + RECORDS).filter(|&f| {
                // SAFETY: a record of a chunk that is there.
                let record = unsafe { *self.pages.record(f) };
                let Some(&(o, page)) = pages.get(&f) else { return !record.object.is_null() };
                assert_eq!((record.object, record.page), (&self.objects[o] as *const Object, page));
                true
            });
            let used = used.count() as u64;
            assert_eq!(used, word & COUNT, "how many records chunk {c} says it has");
            records += used;
        }
        assert_eq!(records, pages.len() as u64);
        let mut by_age = Vec::new();
        let (mut at, mut before) = (self.pages.oldest, NONE);
        while at != NONE {
            by_age.push(pages[&at]);
            // SAFETY: the record of a frame with a page.
            let record = unsafe { *self.pages.record(at) };
            assert_eq!(record.older, before);
            (before, at) = (at, record.newer);
        }
        assert_eq!(self.pages.newest, before);
        assert_eq!(by_age, self.by_age.values().copied().collect::<Vec<_>>(), "the list by age");
        assert!(pages.keys().all(|f| !kept.contains(f)), "a frame is a page's and kept");
        assert_eq!(self.pages.held(), (kept.len() + pages.len()) as u64);
        assert_eq!(self.arena.out(), self.pages.held(), "frames lost");
        for (o, page) in self.written.keys().copied().collect::<Vec<_>>() {
            self.verify(o, page);
        }
    }

    /// The tables below `word` go into `kept`, and the pages, from
    /// number `first << 9` or so on, into `found`.
    fn walk(&self, word: u64, levels: u32, first: u64, kept: &mut BTreeSet<u64>, found: &mut Vec<(u64, u64)>) {
        if word == 0 {
            return;
        }
        if levels == 0 {
            assert_eq!(word & COUNT, 1);
            found.push((first, word >> COUNT_BITS));
            return;
        }
        assert!(kept.insert(word >> COUNT_BITS), "a frame is kept twice");
        let mut used = 0;
        for i in 0..ENTRIES {
            // SAFETY: an entry of a table that is there.
            let entry = unsafe { *self.pages.entry(word, i, 0) };
            used += u64::from(entry != 0);
            self.walk(entry, levels - 1, first * ENTRIES + i, kept, found);
        }
        assert!(used > 0, "an empty table was kept");
        assert_eq!(used, word & COUNT, "how many entries a table says it has");
    }
}

#[test]
fn trees_are_as_deep_as_their_objects_are_large() {
    for (pages, levels) in [
        (1, 0),
        (2, 1),
        (512, 1),
        (513, 2),
        (1 << 18, 2),
        ((1 << 18) + 1, 3),
        (1 << 27, 3),
        (1 << 28, 4),
        (u64::MAX, 8),
    ] {
        assert_eq!(Object::new(pages).levels, levels, "{pages} pages");
    }
    assert_eq!(LEVELS, 8);
}

#[test]
fn a_page_is_found_until_it_is_taken_back() {
    let arena = Arena::new(256, 1);
    let mut table = arena.table();
    // The first and last page of objects of each depth.
    let sizes = [1, 2, 512, 513, 1 << 18, (1 << 18) + 1, 1 << 28, u64::MAX];
    let mut pair = Pair::new(arena, &mut table, &sizes);
    for (o, &size) in sizes.iter().enumerate() {
        pair.verify(o, 0);
        pair.write(o, 0);
        if size > 1 {
            pair.write(o, size - 1);
            pair.verify(o, size / 2);
        }
        // Past the end nothing is found, not even another page.
        assert_eq!(pair.pages.find(&pair.objects[o], size), None);
        pair.check();
    }
    while pair.take_oldest() {
        pair.check();
    }
    assert_eq!((pair.pages.held(), pair.arena.out()), (0, 0));
}

#[test]
fn a_page_written_again_is_the_newest() {
    let arena = Arena::new(64, 2);
    let mut table = arena.table();
    let mut pair = Pair::new(arena, &mut table, &[512]);
    for page in 0..5 {
        pair.write(0, page);
    }
    // The oldest, one in the middle, the newest, and the newest again.
    for page in [0, 2, 4, 4] {
        pair.write(0, page);
        pair.check();
    }
    for (left, page) in [1, 3, 0, 2, 4].into_iter().enumerate() {
        assert!(pair.pages.find(&pair.objects[0], page).is_some(), "page {page} went too early");
        assert!(pair.take_oldest());
        assert_eq!(pair.pages.find(&pair.objects[0], page), None, "page {page} did not go");
        assert_eq!(pair.objects[0].held(), 4 - left as u64);
    }
    assert!(!pair.take_oldest());
}

#[test]
fn a_page_that_lacks_frames_changes_nothing() {
    let mut arena = Arena::new(64, 3);
    let frame = arena.take().unwrap();
    let mut table = arena.table();
    let mut pair = Pair::new(arena, &mut table, &[1 << 28]);
    let mut spare = Spare::default();
    // Four tables and a chunk.
    for more in (1..=5).rev() {
        // SAFETY: as in `Pair::write`.
        assert_eq!(unsafe { pair.pages.insert(&pair.objects[0], 7, frame, &mut spare) }, Err(more));
        assert_eq!((pair.pages.held(), pair.objects[0].held()), (0, 0));
        assert_eq!(pair.pages.find(&pair.objects[0], 7), None);
        spare.give(pair.arena.take().unwrap());
    }
    // SAFETY: as above.
    assert_eq!(unsafe { pair.pages.insert(&pair.objects[0], 7, frame, &mut spare) }, Ok(()));
    assert_eq!(pair.pages.find(&pair.objects[0], 7), Some(frame));
    assert!(spare.take().is_none());
    assert_eq!(pair.pages.held(), 6);
}

#[test]
fn the_page_in_a_frame_goes_whatever_its_age() {
    let arena = Arena::new(300, 4);
    let mut table = arena.table();
    let mut pair = Pair::new(arena, &mut table, &[1000, 3]);
    for page in 0..200 {
        pair.write(0, page * 5);
    }
    for page in 0..3 {
        pair.write(1, page);
    }
    for (o, page) in [(0, 500), (1, 1), (0, 0), (1, 2), (0, 995)] {
        let frame = pair.pages.find(&pair.objects[o], page).unwrap();
        assert!(pair.pages.take(frame, &mut |f| pair.arena.give(f)));
        let stamp = pair.written.remove(&(o, page)).unwrap();
        pair.by_age.remove(&stamp);
        pair.check();
        assert!(!pair.pages.take(frame, &mut |_| unreachable!()), "a page is taken back once");
    }
    // Nor is there one in a table, or past the last frame.
    let table = pair.objects[0].root.load(Ordering::Relaxed) >> COUNT_BITS;
    assert!(!pair.pages.take(table, &mut |_| unreachable!()));
    assert!(!pair.pages.take(1 << 40, &mut |_| unreachable!()));
}

#[test]
fn an_object_goes_a_step_at_a_time() {
    // Pages far apart have tables of their own: 700 of them take some
    // 1,700 frames.
    let arena = Arena::new(3000, 5);
    let mut table = arena.table();
    let mut pair = Pair::new(arena, &mut table, &[1 << 28, 600]);
    for page in 0..700 {
        pair.write(0, page * 100_003);
    }
    for page in 0..600 {
        pair.write(1, page);
    }
    assert_eq!((pair.objects[0].held(), pair.objects[1].held()), (700, 600));
    let mut steps = 0;
    loop {
        let before = pair.objects[1].held();
        let done = pair.pages.clear(&pair.objects[1], 256, &mut |f| pair.arena.give(f));
        steps += 1;
        assert_eq!(pair.objects[1].held(), before.saturating_sub(256));
        assert_eq!(done, before <= 256);
        pair.written.retain(|&(o, page), _| o == 0 || pair.pages.find(&pair.objects[1], page).is_some());
        pair.by_age.retain(|_, page| pair.written.contains_key(page));
        pair.check();
        if done {
            break;
        }
    }
    assert_eq!(steps, 3);
    // An object with no page is cleared, whatever was in it.
    assert!(pair.pages.clear(&pair.objects[1], 0, &mut |_| unreachable!()));
    assert!(!pair.pages.clear(&pair.objects[0], 699, &mut |f| pair.arena.give(f)));
    assert!(pair.pages.clear(&pair.objects[0], 1, &mut |f| pair.arena.give(f)));
    assert_eq!((pair.pages.held(), pair.arena.out()), (0, 0));
}

#[test]
fn it_does_what_the_slow_one_does() {
    // Fewer frames than the pages written, so that the oldest go all
    // the time, for pages, tables and chunks alike.
    let arena = Arena::new(700, 6);
    let mut table = arena.table();
    let sizes = [1, 40, 900, 1 << 20, 1 << 28];
    let mut pair = Pair::new(arena, &mut table, &sizes);
    let mut rng = Rng(0x5eed_cafe);
    // Memory others take meanwhile, and give back.
    let mut others = Vec::new();
    let mut most = 0;
    for step in 0..60_000u32 {
        let o = rng.below(sizes.len() as u64) as usize;
        // Pages near each other, and pages far apart.
        let near = rng.below(sizes[o].min(300));
        let page = if rng.below(4) == 0 { rng.below(sizes[o]) } else { near };
        match rng.below(100) {
            0..70 => pair.write(o, page),
            70..90 => pair.verify(o, page),
            90..93 => {
                pair.take_oldest();
            }
            93..96 if others.len() < 500 => others.push(pair.frame()),
            96..99 if !others.is_empty() => {
                let i = rng.below(others.len() as u64) as usize;
                pair.arena.give(others.swap_remove(i));
            }
            99 if step % 7 == 0 => {
                let most = rng.below(200) as usize;
                pair.pages.clear(&pair.objects[o], most, &mut |f| pair.arena.give(f));
                pair.written.retain(|&(at, page), _| at != o || pair.pages.find(&pair.objects[o], page).is_some());
                pair.by_age.retain(|_, page| pair.written.contains_key(page));
            }
            _ => {}
        }
        most = most.max(pair.pages.held());
        if step % 503 == 0 {
            // The arena counts the others' frames as out too.
            core::mem::take(&mut others).into_iter().for_each(|f| pair.arena.give(f));
            pair.check();
        }
    }
    assert!(most > 600, "memory was never short");
    others.into_iter().for_each(|f| pair.arena.give(f));
    while pair.take_oldest() {}
    assert_eq!((pair.pages.held(), pair.arena.out()), (0, 0));
}
