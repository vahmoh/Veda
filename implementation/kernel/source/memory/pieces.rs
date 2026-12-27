// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Kernel memory in pieces: single frames, mapped one after another in a
//! region of the kernel's address space of their own.
//!
//! The heap takes an allocation over 2 KiB as frames in a row, which cost
//! nothing but finding them. Memory that has been in use for a while may
//! have no such run, however much of it is free, and most of those
//! allocations have no way to fail: a channel's queue that grows, a
//! process's table of handles. They come from here then, and only then, as
//! this costs page-table work, and a TLB shootdown when the memory goes.
//!
//! The heap stands on this, so nothing here uses the heap.

use core::ptr::NonNull;

use kernel::memory::frames;

use super::paging::{self, Flags};
use super::{PAGE_SIZE, phys, phys_to_virt};
use crate::architecture;
use crate::synchronization::SpinLock;

const BASE: u64 = architecture::memory::PIECES_BASE;
const SIZE: u64 = architecture::memory::PIECES_SIZE;

/// Not global, as kernel stacks are not (`kvirt`): what is unmapped must be
/// forgotten by a flush of the TLB's non-global entries.
const FLAGS: Flags = Flags { global: false, ..Flags::KERNEL_RW };

/// The region's pages: twice as many as there are frames, so that frames run
/// out before room for them does, however the region is broken up.
struct Region {
    /// A bit for each page, set while it is in use, as the frame allocator
    /// has them for frames.
    used: &'static mut [u64],
    pages: u64,
}

static REGION: SpinLock<Option<Region>> = SpinLock::new(None);

/// Makes the table of the region's pages, all of them free.
pub fn init() {
    let pages = (2 * phys::frame_count()).min(SIZE / PAGE_SIZE);
    let words = pages.div_ceil(64);
    let frames = (words * 8).div_ceil(PAGE_SIZE).max(1);
    let table = phys::alloc_contiguous(frames, PAGE_SIZE, u64::MAX).expect("no memory for the table of pieces");
    // SAFETY: freshly allocated, zeroed, direct-mapped memory that nothing
    // else reaches, as long as the kernel runs.
    let used = unsafe { core::slice::from_raw_parts_mut(phys_to_virt(table) as *mut u64, words as usize) };
    *REGION.lock() = Some(Region { used, pages });
}

impl Region {
    /// Takes the lowest `count` free pages in a row, from a multiple of
    /// `align` pages on: the first of them.
    fn take(&mut self, count: u64, align: u64) -> Option<u64> {
        let first = frames::find_run(|w| self.used[w], count, align, self.pages)?;
        for page in first..first + count {
            self.used[(page / 64) as usize] |= 1 << (page % 64);
        }
        Some(first)
    }

    /// The `count` pages from `first` on are free again.
    fn give(&mut self, first: u64, count: u64) {
        for page in first..first + count {
            self.used[(page / 64) as usize] &= !(1 << (page % 64));
        }
    }
}

/// Whether `address` is one of memory in pieces.
pub fn holds(address: u64) -> bool {
    (BASE..BASE + SIZE).contains(&address)
}

/// `count` pages of memory at a multiple of `align` bytes, filled with
/// zeroes if `zeroed`: `None` if too few frames are free.
pub fn alloc(count: u64, align: u64, zeroed: bool) -> Option<NonNull<u8>> {
    let first = REGION.lock().as_mut()?.take(count, align / PAGE_SIZE)?;
    let base = BASE + first * PAGE_SIZE;
    for page in 0..count {
        if !map_frame(base + page * PAGE_SIZE, zeroed) {
            unmap(base, page);
            REGION.lock().as_mut()?.give(first, count);
            return None;
        }
    }
    NonNull::new(base as *mut u8)
}

/// Gives back memory [`alloc`] gave out.
///
/// # Safety
///
/// `block` has `count` pages, as it was given out, and nothing uses it any
/// more.
pub unsafe fn free(block: NonNull<u8>, count: u64) {
    let base = block.as_ptr() as u64;
    unmap(base, count);
    if let Some(region) = REGION.lock().as_mut() {
        region.give((base - BASE) / PAGE_SIZE, count);
    }
}

/// Maps a frame at `virt`: `false` if there is none, or no memory for the
/// page tables.
fn map_frame(virt: u64, zeroed: bool) -> bool {
    let Some(frame) = (if zeroed { phys::alloc_zeroed() } else { phys::alloc() }) else { return false };
    let mapped = paging::map(paging::kernel_root(), virt, frame, FLAGS, false).is_ok();
    if !mapped {
        phys::free(frame);
    }
    mapped
}

/// Unmaps the `count` pages from `base` on, and frees their frames once no
/// TLB leads to them.
fn unmap(base: u64, count: u64) {
    // The frames, in a list that takes no memory: each holds the address of
    // the one before.
    let mut last: Option<u64> = None;
    for page in 0..count {
        let frame = paging::unmap(paging::kernel_root(), base + page * PAGE_SIZE).expect("memory in pieces is mapped");
        // SAFETY: a frame, which is direct-mapped, of memory that nothing
        // uses any more.
        unsafe { (phys_to_virt(frame) as *mut Option<u64>).write(last) };
        last = Some(frame);
    }
    architecture::tlb::shootdown(base, count * PAGE_SIZE);
    while let Some(frame) = last {
        // SAFETY: written above, and not freed yet.
        last = unsafe { (phys_to_virt(frame) as *const Option<u64>).read() };
        phys::free(frame);
    }
}
