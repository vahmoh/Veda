// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Memory for the parts of the loader that allocate: opening an encrypted
//! home ([`crate::unlock`]) takes hundreds of megabytes for a moment, and
//! gives them back.
//!
//! Every allocation is whole pages of the firmware's, which there are few
//! of. What is still allocated when the kernel starts is loader data to it,
//! which it takes back. What was secret is wiped by whoever allocated it.

use core::alloc::{GlobalAlloc, Layout};
use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};

use bootloader::memory::memory_type;

use crate::PAGE;
use crate::uefi::{AllocateType, BootServices, is_error};

/// The firmware's services that give the memory; null without them, when
/// there is none to be had.
static FIRMWARE: AtomicPtr<BootServices> = AtomicPtr::new(ptr::null_mut());

struct Heap;

#[global_allocator]
static HEAP: Heap = Heap;

/// Takes memory from `firmware` from now on.
///
/// # Safety
/// They are the firmware's boot services, and stay it until [`close`].
pub unsafe fn open(firmware: *mut BootServices) {
    FIRMWARE.store(firmware, Ordering::Relaxed);
}

/// The boot services end: no memory is taken or given back any more.
pub fn close() {
    FIRMWARE.store(ptr::null_mut(), Ordering::Relaxed);
}

fn pages(layout: Layout) -> usize {
    layout.size().div_ceil(PAGE as usize)
}

// SAFETY: each allocation is pages of its own, which are aligned to a page;
// what asks for more gets none.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: null, or the firmware's boot services (`open`).
        let firmware = unsafe { FIRMWARE.load(Ordering::Relaxed).as_ref() };
        let Some(firmware) = firmware.filter(|_| layout.align() <= PAGE as usize) else { return ptr::null_mut() };
        let mut at = 0;
        // SAFETY: a plain call of the firmware's, with room for its answer.
        let status = unsafe {
            (firmware.allocate_pages)(AllocateType::AnyPages, memory_type::LOADER_DATA, pages(layout), &mut at)
        };
        if is_error(status) { ptr::null_mut() } else { at as *mut u8 }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        // SAFETY: as in `alloc`.
        if let Some(firmware) = unsafe { FIRMWARE.load(Ordering::Relaxed).as_ref() } {
            // SAFETY: the pages that `alloc` took for this layout.
            unsafe { (firmware.free_pages)(at as u64, pages(layout)) };
        }
    }
}
