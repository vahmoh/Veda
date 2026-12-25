// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Pages that can be taken back: the frames that hold them, whose they are
//! and which was written longest ago.
//!
//! A program keeps in them what it can do without (a cache), and the kernel
//! takes them back when memory is short, the oldest first. It may find
//! memory short in the middle of anything it does, its own heap taking a
//! page among it, so a page must go without anything being allocated, and
//! without the heap. All that is kept here is therefore in frames too: they
//! come in with the pages that need them ([`Spare`]), and go with the last
//! of those:
//!
//! - for each [`Object`] a tree of *tables* leads from its pages' numbers to
//!   their frames, as a processor's page tables do, as deep as the object
//!   is large. (In a hash table a program could choose its pages so that
//!   they all meet in one place.)
//! - for each frame with a page a [`Record`] says whose page it is, and
//!   which were written just before and after it: the list by age. A frame
//!   of records (a *chunk*) covers 128 frames, and is found through a table
//!   that has a word for each chunk.
//!
//! Finding a page, putting one in and taking one back each take a constant
//! time (a table is looked up for each level of the tree). What is kept
//! for the pages never outlives them, so with the last page taken back
//! every frame is free again ([`Discardable::held`]).
//!
//! The structure is not thread-safe by itself (wrap it in a lock). The
//! tests compare it with a slow one that does the same.

use core::sync::atomic::{AtomicU64, Ordering};

/// The size of a page, and of a frame.
pub const PAGE: usize = 4096;

/// The entries of a table: 512, or 9 bits of a page's number.
const ENTRIES: u64 = (PAGE / size_of::<u64>()) as u64;
const ENTRY_BITS: u32 = ENTRIES.trailing_zeros();

/// The most levels of tables an object has: as many as reach any page's
/// number.
const LEVELS: usize = u64::BITS.div_ceil(ENTRY_BITS) as usize;

/// The records of a chunk.
const RECORDS: u64 = (PAGE / size_of::<Record>()) as u64;

/// A word that leads to a frame has the frame's number above these bits,
/// and in them how many entries (of a table) or records (of a chunk) are
/// in use there: at least one, as an empty one goes. So 0 leads nowhere.
/// The word that leads to a page has 1 there.
const COUNT_BITS: u32 = 12;
const COUNT: u64 = (1 << COUNT_BITS) - 1;

/// No frame: the end of the list by age.
const NONE: u64 = u64::MAX;

/// Whose page a frame holds.
#[repr(C)]
#[derive(Clone, Copy)]
struct Record {
    /// Null: the frame holds none.
    object: *const Object,
    page: u64,
    /// The frames of the pages written just before and after it.
    older: u64,
    newer: u64,
}

/// A memory object of such pages: where its tree starts.
pub struct Object {
    /// How many pages it has room for.
    pages: u64,
    /// The levels of tables between it and a page.
    levels: u32,
    /// The word that leads to its first table, or to its only page.
    root: AtomicU64,
    /// How many of its pages are there.
    held: AtomicU64,
}

impl Object {
    /// An object with room for `pages` pages, none of which is there.
    pub const fn new(pages: u64) -> Object {
        let last = pages.saturating_sub(1);
        let levels = (u64::BITS - last.leading_zeros()).div_ceil(ENTRY_BITS);
        Object { pages, levels, root: AtomicU64::new(0), held: AtomicU64::new(0) }
    }

    /// How many of its pages are there.
    pub fn held(&self) -> u64 {
        self.held.load(Ordering::Relaxed)
    }
}

/// Frames for the tables and the chunk that a page going in needs, beyond
/// its own ([`Discardable::insert`]).
#[derive(Default)]
pub struct Spare {
    frames: [u64; LEVELS + 1],
    len: usize,
}

impl Spare {
    /// Adds `frame`, whatever it holds. No page needs more than there is
    /// room for.
    pub fn give(&mut self, frame: u64) {
        self.frames[self.len] = frame;
        self.len += 1;
    }

    /// Takes one of the frames, if any is left.
    pub fn take(&mut self) -> Option<u64> {
        self.len = self.len.checked_sub(1)?;
        Some(self.frames[self.len])
    }
}

/// All the pages that can be taken back.
pub struct Discardable<'a> {
    /// The address of frame 0: frame `n` is at `base + n * PAGE`.
    base: usize,
    /// For each chunk of records, the word that leads to it.
    chunks: &'a mut [u64],
    /// The frames of the pages written longest ago and last.
    oldest: u64,
    newest: u64,
    held: u64,
}

impl<'a> Discardable<'a> {
    /// The words that the table of [`Discardable::new`] needs for `frames`
    /// frames.
    pub const fn table_len(frames: u64) -> usize {
        frames.div_ceil(RECORDS) as usize
    }

    /// No page yet, among as many frames as `chunks`, all zeroes, covers
    /// ([`Discardable::table_len`]).
    ///
    /// # Safety
    ///
    /// The memory of each frame that comes in ([`Discardable::insert`]) is
    /// at `base + frame * PAGE`, and nothing else reaches it, but for the
    /// pages' own contents, until it is given to the caller's `free` again.
    pub unsafe fn new(base: usize, chunks: &'a mut [u64]) -> Discardable<'a> {
        debug_assert!(chunks.iter().all(|&w| w == 0), "a new table is all zeroes");
        Discardable { base, chunks, oldest: NONE, newest: NONE, held: 0 }
    }

    /// How many frames are held: the pages', and those kept for them, all
    /// of which are free once every page has been taken back.
    pub fn held(&self) -> u64 {
        self.held
    }

    /// The frame that holds page `page` of `object`, if it is there.
    pub fn find(&self, object: &Object, page: u64) -> Option<u64> {
        if page >= object.pages {
            return None;
        }
        let mut word = object.root.load(Ordering::Relaxed);
        for level in (0..object.levels).rev() {
            if word == 0 {
                return None;
            }
            // SAFETY: an entry of a table that is there.
            word = unsafe { *self.entry(word, page, level) };
        }
        (word != 0).then_some(word >> COUNT_BITS)
    }

    /// The page in `frame` was written again: it is the newest.
    pub fn renew(&mut self, frame: u64) {
        if self.newest != frame {
            self.unlink(frame);
            self.link(frame);
        }
    }

    /// Puts `frame` in as page `page` of `object`, which is not there: the
    /// newest. What it needs beyond that frame is taken from `spare`: if
    /// that has too few, nothing is changed, and `Err` says how many more
    /// it needs.
    ///
    /// # Safety
    ///
    /// `object` stays where it is for as long as any of its pages is there
    /// ([`Object::held`]). `frame` and those of `spare` are the caller's to
    /// give, and covered by the table of chunks.
    pub unsafe fn insert(&mut self, object: &Object, page: u64, frame: u64, spare: &mut Spare) -> Result<(), usize> {
        assert!(page < object.pages, "a page past the object's end");
        let missing = self.missing(object, page, frame);
        if missing > spare.len {
            return Err(missing - spare.len);
        }
        let mut word = object.root.as_ptr();
        for level in (0..object.levels).rev() {
            // SAFETY: the object's own word, or an entry of a table that is
            // there, which nothing else reaches meanwhile.
            unsafe {
                if *word == 0 {
                    *word = self.emptied(spare);
                }
                let entry = self.entry(*word, page, level);
                if *entry == 0 {
                    *word += 1;
                }
                word = entry;
            }
        }
        // SAFETY: as above.
        unsafe {
            debug_assert!(*word == 0, "a page that is there already");
            *word = (frame << COUNT_BITS) | 1;
        }
        let chunk = (frame / RECORDS) as usize;
        if self.chunks[chunk] == 0 {
            self.chunks[chunk] = self.emptied(spare);
        }
        self.chunks[chunk] += 1;
        // SAFETY: the frame's record, in a chunk that is there.
        unsafe { *self.record(frame) = Record { object, page, older: NONE, newer: NONE } };
        self.link(frame);
        object.held.fetch_add(1, Ordering::Relaxed);
        self.held += 1;
        Ok(())
    }

    /// Takes back the page written longest ago: `false` if there is none.
    /// `free` gets the frames that go.
    pub fn take_oldest(&mut self, free: &mut impl FnMut(u64)) -> bool {
        let oldest = self.oldest;
        oldest != NONE && self.take(oldest, free)
    }

    /// Takes back the page in `frame`: `false` if it holds none. `free`
    /// gets the frames that go.
    pub fn take(&mut self, frame: u64, free: &mut impl FnMut(u64)) -> bool {
        if self.chunks.get((frame / RECORDS) as usize).is_none_or(|&chunk| chunk == 0) {
            return false;
        }
        // SAFETY: the frame's record, in a chunk that is there.
        let Record { object, page, .. } = unsafe { *self.record(frame) };
        // SAFETY: an object with a page here is where it was as the page
        // went in (`insert`).
        let Some(object) = (unsafe { object.as_ref() }) else { return false };
        self.detach(object, page, free);
        self.forget(object, frame, free);
        true
    }

    /// Takes back up to `most` pages of `object`, whatever their age: `true`
    /// once none is left. `free` gets the frames that go.
    pub fn clear(&mut self, object: &Object, most: usize, free: &mut impl FnMut(u64)) -> bool {
        self.clear_below(object, object.root.as_ptr(), object.levels, most, free);
        object.held() == 0
    }

    /// Takes back up to `most` of the pages of `object` that `word` leads
    /// to through `levels` levels of tables, and the tables left empty:
    /// says how many pages.
    fn clear_below(
        &mut self,
        object: &Object,
        word: *mut u64,
        levels: u32,
        most: usize,
        free: &mut impl FnMut(u64),
    ) -> usize {
        // SAFETY: a word that `insert` wrote, which nothing else reaches
        // meanwhile, and the entries of the table it leads to.
        unsafe {
            if *word == 0 || most == 0 {
                return 0;
            }
            let Some(level) = levels.checked_sub(1) else {
                let frame = *word >> COUNT_BITS;
                *word = 0;
                self.forget(object, frame, free);
                return 1;
            };
            let mut cleared = 0;
            for i in 0..ENTRIES {
                if *word & COUNT == 0 || cleared == most {
                    break;
                }
                let entry = self.entry(*word, i, 0);
                if *entry != 0 {
                    cleared += self.clear_below(object, entry, level, most - cleared, free);
                    if *entry == 0 {
                        *word -= 1;
                    }
                }
            }
            if *word & COUNT == 0 {
                self.held -= 1;
                free(*word >> COUNT_BITS);
                *word = 0;
            }
            cleared
        }
    }

    /// How many frames page `page` of `object` needs beyond `frame`, its
    /// own: for the tables that lead to it and are not there, and for the
    /// chunk with its frame's record.
    fn missing(&self, object: &Object, page: u64, frame: u64) -> usize {
        let chunk = usize::from(self.chunks[(frame / RECORDS) as usize] == 0);
        let mut word = object.root.load(Ordering::Relaxed);
        for level in (0..object.levels).rev() {
            if word == 0 {
                return chunk + level as usize + 1;
            }
            // SAFETY: an entry of a table that is there.
            word = unsafe { *self.entry(word, page, level) };
        }
        chunk
    }

    /// The word that leads to one of the `spare` frames, all zeroes now.
    fn emptied(&mut self, spare: &mut Spare) -> u64 {
        let frame = spare.take().expect("as many frames as were missing");
        // SAFETY: the caller's to give (`insert`), and no one else's.
        unsafe { core::ptr::write_bytes(self.at(frame), 0, PAGE) };
        self.held += 1;
        frame << COUNT_BITS
    }

    /// Takes page `page` out of the tree of `object`, which has it, with
    /// the tables that leaves empty.
    fn detach(&mut self, object: &Object, page: u64, free: &mut impl FnMut(u64)) {
        // The words that lead to the page's tables, the lowest first.
        let mut above = [core::ptr::null_mut::<u64>(); LEVELS];
        let mut word = object.root.as_ptr();
        for level in (0..object.levels).rev() {
            above[level as usize] = word;
            // SAFETY: an entry of a table that is there, as the page is.
            word = unsafe { self.entry(*word, page, level) };
        }
        // SAFETY: the words found above, which nothing else reaches.
        unsafe {
            *word = 0;
            for &word in &above[..object.levels as usize] {
                *word -= 1;
                if *word & COUNT != 0 {
                    break;
                }
                self.held -= 1;
                free(*word >> COUNT_BITS);
                *word = 0;
            }
        }
    }

    /// The page in `frame`, no longer in the tree of `object`, is gone: its
    /// record, its chunk if that was the last in it, and the frame.
    fn forget(&mut self, object: &Object, frame: u64, free: &mut impl FnMut(u64)) {
        self.unlink(frame);
        // SAFETY: the frame's record, in a chunk that is there.
        unsafe { (*self.record(frame)).object = core::ptr::null() };
        let chunk = &mut self.chunks[(frame / RECORDS) as usize];
        *chunk -= 1;
        if *chunk & COUNT == 0 {
            self.held -= 1;
            free(*chunk >> COUNT_BITS);
            *chunk = 0;
        }
        object.held.fetch_sub(1, Ordering::Relaxed);
        self.held -= 1;
        free(frame);
    }

    /// Makes the page in `frame`, which is in no list, the newest.
    fn link(&mut self, frame: u64) {
        // SAFETY: the records of frames with pages.
        unsafe {
            (*self.record(frame)).older = self.newest;
            (*self.record(frame)).newer = NONE;
            match self.newest {
                NONE => self.oldest = frame,
                newest => (*self.record(newest)).newer = frame,
            }
        }
        self.newest = frame;
    }

    /// Takes the page in `frame` out of the list by age.
    fn unlink(&mut self, frame: u64) {
        // SAFETY: the records of frames with pages.
        unsafe {
            let Record { older, newer, .. } = *self.record(frame);
            match older {
                NONE => self.oldest = newer,
                older => (*self.record(older)).newer = newer,
            }
            match newer {
                NONE => self.newest = older,
                newer => (*self.record(newer)).older = older,
            }
        }
    }

    /// Where the memory of `frame` is.
    fn at(&self, frame: u64) -> *mut u8 {
        (self.base + frame as usize * PAGE) as *mut u8
    }

    /// The entry for `page` in the table `word` leads to, `level` levels
    /// above the lowest.
    fn entry(&self, word: u64, page: u64, level: u32) -> *mut u64 {
        let i = (page >> (ENTRY_BITS * level)) % ENTRIES;
        (self.at(word >> COUNT_BITS) as *mut u64).wrapping_add(i as usize)
    }

    /// The record of `frame`, whose chunk is there.
    fn record(&self, frame: u64) -> *mut Record {
        let chunk = self.chunks[(frame / RECORDS) as usize] >> COUNT_BITS;
        (self.at(chunk) as *mut Record).wrapping_add((frame % RECORDS) as usize)
    }
}

// SAFETY: the pointers in the records are to objects that any thread may
// reach (`Object` is `Sync`), and frames are no thread's own.
unsafe impl Send for Discardable<'_> {}

#[cfg(test)]
mod tests {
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
}
