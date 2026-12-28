// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `runtime::heap::blocks`.

use super::*;
use std::vec::Vec;

#[repr(align(4096))]
struct Arena([u8; 1 << 20]);

fn arena() -> std::boxed::Box<Arena> {
    // SAFETY: zeroed bytes are a valid Arena.
    unsafe { std::boxed::Box::new_zeroed().assume_init() }
}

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

#[test]
fn mapping_is_monotonic() {
    let mut last = (0, 0);
    for size in (16..1 << 22).step_by(16) {
        let m = mapping(size);
        assert!(m >= last, "mapping not monotonic at {size}");
        last = m;
    }
}

#[test]
fn alloc_free_roundtrip() {
    let mut a = arena();
    let mut t = Tlsf::new();
    unsafe { t.grow(a.0.as_mut_ptr(), a.0.len(), true) };
    let mut ptrs = Vec::new();
    for i in 0..2000 {
        let size = (i * 37) % 400 + 1;
        let p = t.alloc(size, 16).unwrap();
        assert_eq!(p as usize % 16, 0);
        unsafe { core::ptr::write_bytes(p, (i % 251) as u8, size) };
        ptrs.push((p, size, (i % 251) as u8));
    }
    t.check().unwrap();
    for (i, &(p, size, v)) in ptrs.iter().enumerate() {
        let s = unsafe { core::slice::from_raw_parts(p, size) };
        assert!(s.iter().all(|&b| b == v), "corruption in block {i}");
    }
    // Free every other block, then the rest.
    for (p, _, _) in ptrs.iter().step_by(2) {
        unsafe { t.free(*p).unwrap() };
    }
    t.check().unwrap();
    for (p, _, _) in ptrs.iter().skip(1).step_by(2) {
        unsafe { t.free(*p).unwrap() };
    }
    t.check().unwrap();
    assert_eq!(t.used_bytes(), 0);
    // Everything merged back into one block: a near-full allocation fits.
    let big = t.alloc(a.0.len() - 4 * HEADER, 16).unwrap();
    unsafe { t.free(big).unwrap() };
}

#[test]
fn aligned_allocations() {
    let mut a = arena();
    let mut t = Tlsf::new();
    unsafe { t.grow(a.0.as_mut_ptr(), a.0.len(), true) };
    let mut ptrs = Vec::new();
    for &align in &[32usize, 64, 128, 256, 4096] {
        for size in [1usize, 100, 5000] {
            let p = t.alloc(size, align).unwrap();
            assert_eq!(p as usize % align, 0);
            ptrs.push(p);
        }
    }
    t.check().unwrap();
    for p in ptrs {
        unsafe { t.free(p).unwrap() };
    }
    t.check().unwrap();
    assert_eq!(t.used_bytes(), 0);
}

#[test]
fn grow_extends_region() {
    let mut a = arena();
    let mut t = Tlsf::new();
    let half = a.0.len() / 2;
    unsafe { t.grow(a.0.as_mut_ptr(), half, true) };
    assert!(t.alloc(half, 16).is_err());
    let end = t.end_of_region();
    assert_eq!(end as usize, a.0.as_ptr() as usize + half);
    unsafe { t.grow(end, half, true) };
    let p = t.alloc(half, 16).unwrap();
    t.check().unwrap();
    unsafe { t.free(p).unwrap() };
    t.check().unwrap();
}

#[test]
fn resize_in_place_grows_into_free_neighbour() {
    let mut a = arena();
    let mut t = Tlsf::new();
    unsafe { t.grow(a.0.as_mut_ptr(), a.0.len(), true) };
    let p = t.alloc(100, 16).unwrap();
    let q = t.alloc(100, 16).unwrap();
    unsafe { t.free(q).unwrap() };
    assert!(unsafe { t.resize_in_place(p, 200) });
    assert!(unsafe { Tlsf::usable_size(p) } >= 200);
    assert!(unsafe { t.resize_in_place(p, 50) });
    t.check().unwrap();
    unsafe { t.free(p).unwrap() };
    assert_eq!(t.used_bytes(), 0);
}

#[test]
fn double_and_wild_frees_are_refused() {
    let mut a = arena();
    let mut t = Tlsf::new();
    // Before there is a region, nothing is an allocation.
    assert_eq!(unsafe { t.free(a.0.as_mut_ptr()) }, Err(InvalidFree));
    unsafe { t.grow(a.0.as_mut_ptr(), a.0.len(), true) };
    let p = t.alloc(64, 16).unwrap();
    let q = t.alloc(64, 16).unwrap();
    let r = t.alloc(64, 16).unwrap();
    unsafe { t.free(q).unwrap() };
    // Freed already: as itself, and once merged into a neighbour.
    assert_eq!(unsafe { t.free(q) }, Err(InvalidFree));
    unsafe { t.free(p).unwrap() };
    assert_eq!(unsafe { t.free(q) }, Err(InvalidFree));
    assert_eq!(unsafe { t.free(p) }, Err(InvalidFree));
    // Not the start of an allocation, misaligned, outside the region.
    assert_eq!(unsafe { t.free(r.add(16)) }, Err(InvalidFree));
    assert_eq!(unsafe { t.free(r.add(1)) }, Err(InvalidFree));
    let mut elsewhere = [0u64; 8];
    assert_eq!(unsafe { t.free(elsewhere.as_mut_ptr().add(4) as *mut u8) }, Err(InvalidFree));
    assert_eq!(unsafe { t.free(t.end_of_region()) }, Err(InvalidFree));
    // Nothing changed: the heap is whole and `r` frees once.
    t.check().unwrap();
    assert!(!unsafe { t.resize_in_place(q, 32) });
    unsafe { t.free(r).unwrap() };
    assert_eq!(unsafe { t.free(r) }, Err(InvalidFree));
    t.check().unwrap();
    assert_eq!(t.used_bytes(), 0);
}

#[test]
fn impossible_sizes_and_alignments_fail() {
    let mut a = arena();
    let mut t = Tlsf::new();
    unsafe { t.grow(a.0.as_mut_ptr(), a.0.len(), true) };
    for size in [usize::MAX, usize::MAX - 15, usize::MAX / 2, 1 << 62, (1 << 48) + 1] {
        assert_eq!(t.alloc(size, 16), Err(OutOfMemory), "size {size:#x}");
        assert_eq!(t.alloc(size, 4096), Err(OutOfMemory), "size {size:#x}, aligned");
        assert_eq!(t.alloc_zeroed(size, 64), Err(OutOfMemory), "size {size:#x}, zeroed");
    }
    assert_eq!(t.alloc(16, 1 << 62), Err(OutOfMemory));
    assert_eq!(t.alloc(16, 48), Err(OutOfMemory));
    let small = t.alloc(16, 16).unwrap();
    assert!(!unsafe { t.resize_in_place(small, usize::MAX) });
    t.check().unwrap();
}

#[test]
fn check_finds_corruption() {
    let mut a = arena();
    let mut t = Tlsf::new();
    unsafe { t.grow(a.0.as_mut_ptr(), a.0.len(), true) };
    let p = t.alloc(100, 16).unwrap();
    let q = t.alloc(100, 16).unwrap();
    unsafe { t.free(p).unwrap() };
    t.check().unwrap();
    // The used count.
    t.used += 16;
    assert!(t.check().is_err());
    t.used -= 16;
    // A bitmap.
    t.sl_bitmap[3] ^= 1 << 7;
    assert!(t.check().is_err());
    t.sl_bitmap[3] ^= 1 << 7;
    t.fl_bitmap ^= 1 << 20;
    assert!(t.check().is_err());
    t.fl_bitmap ^= 1 << 20;
    // A free block taken out of its list.
    let freed = unsafe { p.sub(HEADER) } as *mut Block;
    unsafe { t.remove(freed) };
    assert!(t.check().is_err());
    unsafe { t.insert(freed) };
    t.check().unwrap();
    // Dirt in a zeroed block.
    let rest = unsafe { Block::next_phys(q.sub(HEADER) as *mut Block) };
    assert!(unsafe { (*rest).is_zeroed() });
    let byte = unsafe { Block::payload(rest).add(LINKS + 5) };
    unsafe { *byte = 1 };
    assert!(t.check().is_err());
    unsafe { *byte = 0 };
    // A header's size.
    let header = unsafe { q.sub(HEADER) } as *mut Block;
    unsafe { (*header).size_flags += 16 };
    assert!(t.check().is_err());
    unsafe { (*header).size_flags -= 16 };
    t.check().unwrap();
}

#[test]
fn zeroed_allocations_read_as_zeros() {
    let mut a = arena();
    // Memory the allocator is told nothing about.
    a.0.fill(0xa5);
    let mut t = Tlsf::new();
    unsafe { t.grow(a.0.as_mut_ptr(), a.0.len() / 2, false) };
    let zeros = |p: *mut u8, n: usize| unsafe { core::slice::from_raw_parts(p, n) }.iter().all(|&b| b == 0);
    let p = t.alloc_zeroed(1000, 16).unwrap();
    assert!(zeros(p, 1000));
    // Dirty, freed, then reused.
    unsafe { core::ptr::write_bytes(p, 0x5a, 1000) };
    unsafe { t.free(p).unwrap() };
    let q = t.alloc_zeroed(3000, 64).unwrap();
    assert!(zeros(q, 3000));
    // Fresh memory, merged with the dirty end of the region.
    let half = a.0.len() / 2;
    a.0[half..].fill(0);
    unsafe { t.grow(t.end_of_region(), half, true) };
    t.check().unwrap();
    let big = t.alloc_zeroed(200_000, 16).unwrap();
    assert!(zeros(big, 200_000));
    let aligned = t.alloc_zeroed(5000, 4096).unwrap();
    assert!(zeros(aligned, 5000));
    t.check().unwrap();
}

#[test]
fn zeroed_memory_is_not_cleared_again() {
    // Memory said to be zero (it is not, so that what a zeroed
    // allocation clears shows): only the free-list links are cleared,
    // and nothing of a block carved past them.
    let mut a = arena();
    a.0.fill(0xa5);
    let mut t = Tlsf::new();
    unsafe { t.grow(a.0.as_mut_ptr(), a.0.len(), true) };
    let p = t.alloc_zeroed(1000, 16).unwrap();
    let bytes = unsafe { core::slice::from_raw_parts(p, 1000) };
    assert!(bytes[..LINKS].iter().all(|&b| b == 0) && bytes[LINKS..].iter().all(|&b| b == 0xa5));
    let q = t.alloc_zeroed(1000, 4096).unwrap();
    assert!(unsafe { core::slice::from_raw_parts(q, 1000) }.iter().all(|&b| b == 0xa5));
}

#[test]
fn idle_blocks_are_released_after_a_whole_interval() {
    // A region the six blocks fill exactly: 100 (as 112), 200000, 112,
    // 112, 300000 and 112 bytes, each with its header, and the sentinel.
    let mut a = arena();
    let mut t = Tlsf::new();
    unsafe { t.grow(a.0.as_mut_ptr(), 6 * HEADER + 4 * 112 + 500_000 + HEADER, false) };
    let keep = t.alloc(100, 16).unwrap();
    let touched = t.alloc(200_000, 16).unwrap();
    let neighbour = t.alloc(100, 16).unwrap();
    let apart = t.alloc(100, 16).unwrap();
    let idle = t.alloc(300_000, 16).unwrap();
    let guard = t.alloc(100, 16).unwrap();
    unsafe {
        core::ptr::write_bytes(touched, 3, 200_000);
        core::ptr::write_bytes(idle, 7, 300_000);
        t.free(touched).unwrap();
        t.free(idle).unwrap();
    }
    // A pass that gives memory back as the system would: the pages read
    // as zeros afterwards. Returns what it gave back.
    fn pass(t: &mut Tlsf) -> Vec<(usize, usize)> {
        let mut released = Vec::new();
        t.release_idle(4096, 64 << 10, |p, len| {
            unsafe { core::ptr::write_bytes(p, 0, len) };
            released.push((p as usize, len));
            true
        });
        released
    }
    let within = |(at, len): (usize, usize), block: *mut u8, size: usize| {
        at >= block as usize + LINKS && at + len <= block as usize + size
    };
    // The first pass only marks them.
    assert!(pass(&mut t).is_empty());
    // One changes in between (its neighbour is freed into it): it is
    // new again, and only the other is given back.
    unsafe { t.free(neighbour).unwrap() };
    let released = pass(&mut t);
    assert_eq!(released.len(), 1);
    let (at, len) = released[0];
    assert!(at.is_multiple_of(4096) && len.is_multiple_of(4096) && len >= 290_000);
    assert!(within(released[0], idle, 300_000));
    t.check().unwrap();
    // The changed one goes a pass later; the released one, zeroed now,
    // is not offered again.
    let released = pass(&mut t);
    assert_eq!(released.len(), 1);
    assert!(within(released[0], touched, 200_000 + HEADER + 112));
    assert!(pass(&mut t).is_empty());
    assert!(pass(&mut t).is_empty());
    t.check().unwrap();
    let z = t.alloc_zeroed(300_000, 16).unwrap();
    assert_eq!(z, idle);
    assert!(unsafe { core::slice::from_raw_parts(z, 300_000) }.iter().all(|&b| b == 0));
    unsafe {
        t.free(z).unwrap();
        t.free(keep).unwrap();
        t.free(apart).unwrap();
        t.free(guard).unwrap();
    }
    t.check().unwrap();
    assert_eq!(t.used_bytes(), 0);
}

#[test]
fn a_failed_release_keeps_the_block_as_it_was() {
    // A region that holds the two blocks exactly.
    let mut a = arena();
    let mut t = Tlsf::new();
    unsafe { t.grow(a.0.as_mut_ptr(), 2 * HEADER + 500_000 + 16 + HEADER, false) };
    let p = t.alloc(500_000, 16).unwrap();
    let guard = t.alloc(16, 16).unwrap();
    unsafe { core::ptr::write_bytes(p, 9, 500_000) };
    unsafe { t.free(p).unwrap() };
    let mut offered = 0;
    for _ in 0..3 {
        t.release_idle(4096, 4096, |_, _| {
            offered += 1;
            false
        });
    }
    // Offered on every pass once idle, and never taken for zeroed: a
    // zeroed allocation clears it.
    assert_eq!(offered, 2);
    let z = t.alloc_zeroed(500_000, 16).unwrap();
    assert_eq!(z, p);
    assert!(unsafe { core::slice::from_raw_parts(z, 500_000) }.iter().all(|&b| b == 0));
    unsafe { t.free(guard).unwrap() };
    t.check().unwrap();
}

#[test]
fn randomized_stress() {
    // The region starts small and grows when an allocation does not
    // fit, as the runtime's heap does.
    const STEP: usize = 64 << 10;
    let mut a = arena();
    let base = a.0.as_mut_ptr();
    let mut t = Tlsf::new();
    unsafe { t.grow(base, STEP, true) };
    let mut grown = STEP;
    // Each allocation, its size, and the byte it is filled with.
    let mut live: Vec<(*mut u8, usize, u8)> = Vec::new();
    let mut rng = Rng(0x1234_5678);
    let mut fill = 0u8;
    let filled = |p: *mut u8, n: usize, v: u8| unsafe { core::slice::from_raw_parts(p, n) }.iter().all(|&b| b == v);
    // What happened, to make sure every path was taken.
    let (mut resized, mut zeroed_allocs, mut full, mut released) = (0, 0, 0, 0);
    for step in 0..60_000 {
        fill = fill.wrapping_add(1).max(1);
        // Phases that fill the heap and phases that mostly empty it, so
        // that free blocks both get reused and stay idle.
        let frees = if (step / 6000) % 2 == 0 { 3 } else { 7 };
        match rng.below(10) {
            // Free one.
            r if r < frees && !live.is_empty() => {
                let (p, n, v) = live.swap_remove(rng.below(live.len()));
                assert!(filled(p, n, v), "an allocation was overwritten (step {step})");
                unsafe { t.free(p).unwrap() };
            }
            // Resize one in place (or not), keeping what fits.
            r if r == frees && !live.is_empty() => {
                let i = rng.below(live.len());
                let (p, n, v) = live[i];
                let m = rng.below(6000) + 1;
                if unsafe { t.resize_in_place(p, m) } {
                    assert!(filled(p, n.min(m), v), "a resize lost the contents (step {step})");
                    unsafe { core::ptr::write_bytes(p, v, m) };
                    live[i].1 = m;
                    resized += 1;
                }
            }
            // Allocate, aligned or zeroed sometimes; grow when full.
            _ => {
                let large = rng.below(20) == 0;
                let n = rng.below(if large { 60_000 } else { 4000 }) + 1;
                let align = 1 << rng.below(13);
                let zeroed = rng.below(4) == 0;
                let p = loop {
                    let r = if zeroed { t.alloc_zeroed(n, align) } else { t.alloc(n, align) };
                    match r {
                        Ok(p) => break Some(p),
                        Err(OutOfMemory) if grown + STEP <= a.0.len() => {
                            unsafe { t.grow(t.end_of_region(), STEP, true) };
                            grown += STEP;
                        }
                        Err(OutOfMemory) => break None,
                    }
                };
                if p.is_none() {
                    full += 1;
                }
                if let Some(p) = p {
                    assert_eq!(p as usize % align.max(16), 0);
                    assert!(unsafe { Tlsf::usable_size(p) } >= n);
                    if zeroed {
                        assert!(filled(p, n, 0), "a zeroed allocation is not zero (step {step})");
                        zeroed_allocs += 1;
                    }
                    unsafe { core::ptr::write_bytes(p, fill, n) };
                    live.push((p, n, fill));
                }
            }
        }
        if step % 499 == 0 {
            // Give back what stayed free, as the runtime does.
            t.release_idle(4096, 8192, |p, len| {
                unsafe { core::ptr::write_bytes(p, 0, len) };
                released += len;
                true
            });
            t.check().unwrap();
            for &(p, n, v) in &live {
                assert!(filled(p, n, v), "an allocation was overwritten (step {step})");
            }
        }
    }
    assert_eq!(t.end_of_region() as usize, base as usize + grown);
    assert!(grown > STEP, "the region never grew");
    assert!(resized > 0 && zeroed_allocs > 0 && full > 0 && released > 0);
    t.check().unwrap();
    for (p, n, v) in live {
        assert!(filled(p, n, v));
        unsafe { t.free(p).unwrap() };
    }
    assert_eq!(t.used_bytes(), 0);
    t.check().unwrap();
}
