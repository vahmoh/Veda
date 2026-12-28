// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Memory management: physical frames, page tables, the kernel heap, its
//! memory in pieces, kernel virtual allocations, memory objects (VMOs),
//! those whose pages a program supplies (pagers) and those whose pages can
//! be taken back, user address spaces and their copies (copy-on-write), the
//! frames of large objects that wait to be freed, and what the system ends
//! when memory runs out.
//!
//! What of it takes neither the hardware nor the kernel's own state is the
//! library's (`library.rs`, beside this): the searches of the bitmap of
//! frames, the pages that can be taken back, and the slabs of the heap.

pub mod aspace;
pub mod cow;
pub mod discardable;
pub mod freeing;
pub mod heap;
pub mod kvirt;
pub mod oom;
pub mod pager;
pub mod paging;
pub mod phys;
pub mod pieces;
pub mod user;
pub mod vmo;

pub const PAGE_SIZE: u64 = crate::architecture::paging::PAGE_SIZE;

/// Virtual address of physical address `phys` in the direct map.
#[inline]
pub fn phys_to_virt(phys: u64) -> u64 {
    bootinfo::HHDM_BASE + phys
}

/// Inverse of [`phys_to_virt`] for direct-map addresses.
#[inline]
pub fn virt_to_phys(virt: u64) -> u64 {
    debug_assert!(virt >= bootinfo::HHDM_BASE);
    virt - bootinfo::HHDM_BASE
}

#[inline]
pub const fn page_align_down(x: u64) -> u64 {
    x & !(PAGE_SIZE - 1)
}

#[inline]
pub const fn page_align_up(x: u64) -> u64 {
    (x + PAGE_SIZE - 1) & !(PAGE_SIZE - 1)
}

/// [`page_align_up`] for sizes that come from user space: `None` where the
/// rounding would overflow.
#[inline]
pub const fn checked_page_align_up(x: u64) -> Option<u64> {
    match x.checked_add(PAGE_SIZE - 1) {
        Some(v) => Some(v & !(PAGE_SIZE - 1)),
        None => None,
    }
}
