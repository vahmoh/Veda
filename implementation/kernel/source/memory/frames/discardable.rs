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
#[path = "../../../../../verification/unit/kernel/memory/frames/discardable/tests.rs"]
mod tests;
