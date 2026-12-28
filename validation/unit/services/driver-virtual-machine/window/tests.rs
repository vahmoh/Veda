// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `driver_virtual_machine::window`.

use alloc::vec::Vec;

use super::*;

const PAGE: u64 = 4096;

/// A window of `pages` pages from 64 GiB.
fn window(pages: u64) -> Window {
    Window::new((64 << 30)..(64 << 30) + pages * PAGE)
}

/// Unmaps: out of use, then free.
fn unmap(w: &mut Window, start: u64, len: u64) {
    assert!(w.unuse(start, len).is_some());
    w.free(start, len);
}

#[test]
fn mappings_take_the_window_from_its_start_until_it_is_full() {
    let mut w = window(4);
    let base = 64 << 30;
    assert_eq!(w.take(PAGE, 0), Some(base));
    assert_eq!(w.take(2 * PAGE, 0), Some(base + PAGE));
    assert_eq!(w.take(2 * PAGE, 0), None);
    assert_eq!(w.take(PAGE, 0), Some(base + 3 * PAGE));
    assert_eq!(w.take(PAGE, 0), None);
    assert_eq!(w.take(0, 0), None);
}

#[test]
fn freed_ranges_join_their_neighbours() {
    let mut w = window(8);
    let a: Vec<u64> = (0..8).map(|_| w.take(PAGE, 0).unwrap()).collect();
    // Freed out of order: the free ranges join into one again.
    for i in [1, 3, 2, 0, 7, 5, 6, 4] {
        unmap(&mut w, a[i], PAGE);
    }
    assert_eq!(w.free.len(), 1);
    assert_eq!(w.by_length.len(), 1);
    assert_eq!(w.take(8 * PAGE, 0), Some(a[0]));
}

#[test]
fn a_mapping_takes_the_free_range_that_fits_it_best() {
    let mut w = window(16);
    let a = w.take(4 * PAGE, 0).unwrap();
    let b = w.take(PAGE, 0).unwrap();
    let c = w.take(2 * PAGE, 0).unwrap();
    let _d = w.take(PAGE, 0).unwrap();
    // Free: 4 pages at a, 2 at c, and the 8 at the end.
    unmap(&mut w, a, 4 * PAGE);
    unmap(&mut w, c, 2 * PAGE);
    assert_eq!(w.take(2 * PAGE, 0), Some(c));
    assert_eq!(w.take(3 * PAGE, 0), Some(a));
    assert_eq!(w.take(PAGE, 0), Some(a + 3 * PAGE));
    assert!(w.unuse(b, PAGE).is_some());
}

#[test]
fn a_range_being_unmapped_is_no_one_elses() {
    let mut w = window(1);
    let a = w.take(PAGE, 7).unwrap();
    // Only a mapping of its length is found, once, with what it maps.
    assert_eq!(w.unuse(a, 2 * PAGE), None);
    assert_eq!(w.unuse(a + PAGE, PAGE), None);
    assert_eq!(w.unuse(a, PAGE), Some(7));
    assert_eq!(w.unuse(a, PAGE), None, "a second unmapping of the same range finds nothing");
    // While the kernel unmaps it, no mapping takes it.
    assert_eq!(w.take(PAGE, 0), None);
    // The kernel could not: it is the mapping's again.
    w.reuse(a, PAGE, 7);
    assert_eq!(w.take(PAGE, 0), None);
    assert_eq!(w.unuse(a, PAGE), Some(7));
    w.free(a, PAGE);
    assert_eq!(w.take(PAGE, 0), Some(a));
}

#[test]
fn many_small_mappings() {
    let mut w = window(1 << 16);
    let all: Vec<u64> = (0..1 << 16).map(|_| w.take(PAGE, 0).unwrap()).collect();
    assert_eq!(w.take(PAGE, 0), None);
    // Every other one freed: none of the free ranges holds two pages.
    for &a in all.iter().step_by(2) {
        unmap(&mut w, a, PAGE);
    }
    assert_eq!(w.take(2 * PAGE, 0), None);
    for &a in all.iter().skip(1).step_by(2) {
        unmap(&mut w, a, PAGE);
    }
    assert_eq!(w.take(1 << 16 << 12, 0), Some(all[0]));
}
