// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Discardable memory (`abi::vmo_flags::DISCARDABLE`): pages a program can
//! do without, as those of a cache, which the kernel takes back when memory
//! is short.
//!
//! They fill memory that would be free otherwise, so they count as free
//! ([`held`], [`phys::stats`]). An allocation that finds too few frames
//! free takes some of them back, those written longest ago first, before
//! anything is refused or a process ended ([`phys`]), user space's
//! allocations and the kernel's own alike. The kernel's own may be its
//! heap's, so nothing here touches the heap: what is known of the pages is
//! in frames as they are (`kernel::memory::frames::discardable`).
//!
//! No page is ever mapped. The calls that write and read one copy straight
//! between it and the caller's memory, under the lock, so that it does not
//! go half copied.

use alloc::sync::Arc;
use core::ops::Range;
use core::sync::atomic::{AtomicU64, Ordering};

use abi::Error;
use kernel::memory::frames::discardable::{Discardable, Object, Spare};

use super::{PAGE_SIZE, freeing, phys, phys_to_virt};
use crate::synchronization::SpinLock;

static PAGES: SpinLock<Option<Discardable<'static>>> = SpinLock::new(None);
/// How many frames they hold, for those that only ask.
static HELD: AtomicU64 = AtomicU64::new(0);

/// Makes the table that finds what is known of a frame, for the frames the
/// allocator has (`phys::frame_count`): 8 bytes for each 512 KiB of memory.
pub fn init() {
    let words = Discardable::table_len(phys::frame_count());
    let pages = (words as u64 * 8).div_ceil(PAGE_SIZE).max(1);
    let base = phys::alloc_contiguous(pages, PAGE_SIZE, u64::MAX).expect("no memory for the discardable pages' table");
    // SAFETY: freshly allocated, zeroed, direct-mapped memory that nothing
    // else reaches, as long as the kernel runs.
    let table = unsafe { core::slice::from_raw_parts_mut(phys_to_virt(base) as *mut u64, words) };
    // SAFETY: frames are direct-mapped, and those that come in are allocated
    // for it, until `free` gets them.
    *PAGES.lock() = Some(unsafe { Discardable::new(phys_to_virt(0) as usize, table) });
}

/// How many frames the pages hold, with what is kept for them: all free
/// once every page is taken back.
pub fn held() -> u64 {
    HELD.load(Ordering::Relaxed)
}

/// Does `f` with the pages.
fn with<R>(f: impl FnOnce(&mut Discardable<'static>) -> R) -> Option<R> {
    let mut guard = PAGES.lock();
    let pages = guard.as_mut()?;
    let result = f(pages);
    HELD.store(pages.held(), Ordering::Relaxed);
    Some(result)
}

/// A frame the pages held, by its number, is free.
fn free(frame: u64) {
    phys::free(frame * PAGE_SIZE);
}

/// What is in `frame`, one of the pages' (by its number).
fn contents(frame: u64) -> *mut [u8] {
    core::ptr::slice_from_raw_parts_mut(phys_to_virt(frame * PAGE_SIZE) as *mut u8, PAGE_SIZE as usize)
}

/// Takes back up to `most` pages, those written longest ago first: `false`
/// if there are none.
pub fn take_back(most: u64) -> bool {
    held() > 0 && with(|pages| (0..most).take_while(|_| pages.take_oldest(&mut free)).count() > 0) == Some(true)
}

/// Takes back the pages in the `count` frames from `first` on (by their
/// numbers), whatever their age: `false` if there are none.
pub fn take_run(first: u64, count: u64) -> bool {
    with(|pages| (first..first + count).filter(|&frame| pages.take(frame, &mut free)).count() > 0) == Some(true)
}

/// Takes back up to [`freeing::STEP`] pages of `object`, which is gone:
/// `true` once none is left.
pub fn clear(object: &Object) -> bool {
    with(|pages| pages.clear(object, freeing::STEP, &mut free)) != Some(false)
}

/// Has `copy` read page `page` of `object`: `NotFound` if it is not there.
/// `copy` runs under the lock.
pub fn read(object: &Object, page: u64, copy: impl FnOnce(&[u8]) -> Result<(), Error>) -> Result<(), Error> {
    with(|pages| {
        let frame = pages.find(object, page).ok_or(Error::NotFound)?;
        // SAFETY: a page that is there, which nothing writes meanwhile.
        copy(unsafe { &*contents(frame) })
    })
    .unwrap_or(Err(Error::NotFound))
}

/// Has `copy` write the bytes `within` page `page` of `object`, which is
/// the newest then. A page that is not there gets a frame first, and is
/// zeros elsewhere: `NoMemory` if none is free but the kernel's reserve,
/// once the oldest pages have gone. `copy` may run under the lock.
pub fn write(
    object: &Arc<Object>,
    page: u64,
    within: Range<usize>,
    copy: impl Fn(&mut [u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    let there = with(|pages| {
        let frame = pages.find(object, page)?;
        pages.renew(frame);
        // SAFETY: a page that is there, which nothing else reaches meanwhile.
        Some(copy(unsafe { &mut (&mut *contents(frame))[within.clone()] }))
    });
    if let Some(Some(written)) = there {
        return written;
    }
    let whole = within.len() == PAGE_SIZE as usize;
    let frame = if whole { phys::alloc_user() } else { phys::alloc_user_zeroed() }.ok_or(Error::NoMemory)? / PAGE_SIZE;
    // SAFETY: a new frame, no one else's.
    let mut put = copy(unsafe { &mut (&mut *contents(frame))[within] });
    let mut spare = Spare::default();
    while put.is_ok() {
        let inserted = with(|pages| {
            // SAFETY: an object is in its `Arc` until its pages are gone
            // (`freeing::free_discardable`), and the frames are allocated
            // for it.
            let inserted = unsafe { pages.insert(object, page, frame, &mut spare) };
            if inserted.is_ok() {
                phys::mark_discardable(frame * PAGE_SIZE);
            }
            inserted
        });
        if inserted == Some(Ok(())) {
            break;
        }
        // It needs a frame more for what is kept of it. The allocation may
        // take pages back, this object's among them, so what it needs is
        // looked at again.
        match phys::alloc_user() {
            Some(more) => spare.give(more / PAGE_SIZE),
            None => put = Err(Error::NoMemory),
        }
    }
    if put.is_err() {
        free(frame);
    }
    while let Some(unused) = spare.take() {
        free(unused);
    }
    put
}
