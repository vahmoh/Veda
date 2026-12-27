// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `runtime::heap`.

use super::*;
use std::alloc::{alloc_zeroed, dealloc};
use std::collections::BTreeSet;
use std::vec::Vec;

fn layout(bytes: usize) -> Layout {
    Layout::from_size_align(bytes, 16).unwrap()
}

/// Memory for the record from the host's allocator, as the heap maps
/// it in Veda; the arrays given back are counted.
fn map(bytes: usize) -> Option<usize> {
    // SAFETY: a layout of non-zero size.
    Some(unsafe { alloc_zeroed(layout(bytes)) } as usize)
}

#[test]
fn large_allocations_are_freed_once() {
    let mut large = Large::new();
    let mut gone = Vec::new();
    let page = abi::PAGE_SIZE;
    // More than the first array holds, in no order.
    let mut addrs: Vec<usize> = (0..1000usize).map(|i| (i * 7919 % 1000 + 1) * (8 << 20)).collect();
    for &a in &addrs {
        assert!(large.insert(a, 4 << 20, map, |at, bytes| gone.push((at, bytes))));
    }
    assert!(large.entries().windows(2).all(|w| w[0].0 < w[1].0), "kept in order");
    assert!(!gone.is_empty(), "the arrays it outgrew are given back");
    // Freed with another size, or where nothing is: refused.
    assert!(!large.remove(addrs[0], (4 << 20) + page));
    assert!(!large.remove(addrs[0] + page, 4 << 20));
    addrs.sort_unstable();
    let mut freed = BTreeSet::new();
    for (n, &a) in addrs.iter().enumerate() {
        if n % 3 == 0 {
            assert!(large.remove(a, 4 << 20));
            freed.insert(a);
        }
    }
    // Freed twice: refused; the others are still there.
    for &a in &addrs {
        assert_eq!(large.remove(a, 4 << 20), !freed.contains(&a), "{a:#x}");
    }
    assert!(large.entries().is_empty());
    // SAFETY: the arrays came from `map` with these sizes.
    unsafe {
        for (at, bytes) in gone {
            dealloc(at as *mut u8, layout(bytes));
        }
        dealloc(large.at as *mut u8, layout(large.cap * core::mem::size_of::<LargeEntry>()));
    }
}

#[test]
fn no_memory_for_the_record_is_no_allocation() {
    let mut large = Large::new();
    assert!(!large.insert(8 << 20, 4 << 20, |_| None, |_, _| {}));
    assert!(!large.remove(8 << 20, 4 << 20));
}
