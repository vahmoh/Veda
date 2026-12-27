// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::pci`.

use super::*;
extern crate std;
use std::vec::Vec;

/// A function's configuration space: whether its status register says
/// it has a capability list, where its pointer points, and its
/// entries (where each is, its id, its link to the next).
fn space(listed: bool, pointer: u8, entries: &[(u8, u8, u8)]) -> [u8; 256] {
    let mut space = [0u8; 256];
    space[STATUS as usize] = if listed { STATUS_CAPABILITIES } else { 0 };
    space[CAPABILITIES_POINTER as usize] = pointer;
    for &(at, id, next) in entries {
        space[at as usize] = id;
        space[at as usize + 1] = next;
    }
    space
}

fn listed(space: &[u8; 256]) -> Vec<(u8, u16)> {
    Capabilities::new(|offset| space.get(offset as usize).copied()).map(|c| (c.id, c.offset)).collect()
}

#[test]
fn capabilities_are_listed_as_linked() {
    // The links' reserved low bits are no part of where they point.
    let s = space(true, 0x50, &[(0x50, cap::MSI, 0x73), (0x70, cap::VENDOR, 0x40), (0x40, cap::MSI_X, 0)]);
    assert_eq!(listed(&s), [(cap::MSI, 0x50), (cap::VENDOR, 0x70), (cap::MSI_X, 0x40)]);
}

#[test]
fn a_function_whose_status_says_it_has_no_list_has_none() {
    let s = space(false, 0x50, &[(0x50, cap::MSI, 0)]);
    assert!(listed(&s).is_empty());
}

#[test]
fn a_list_that_goes_round_ends() {
    let s = space(true, 0x40, &[(0x40, cap::VENDOR, 0x80), (0x80, cap::VENDOR, 0x40)]);
    assert_eq!(listed(&s).len(), MOST_CAPABILITIES as usize);
}

#[test]
fn a_link_into_the_header_or_to_nothing_ends_the_list() {
    // Below 0x40 is the header, not a capability.
    let s = space(true, 0x50, &[(0x50, cap::MSI, 0x10), (0x10, cap::VENDOR, 0x50)]);
    assert_eq!(listed(&s), [(cap::MSI, 0x50)]);
    // No device answers for an entry of all ones.
    let s = space(true, 0x50, &[(0x50, cap::MSI, 0x60), (0x60, 0xFF, 0x70), (0x70, cap::VENDOR, 0)]);
    assert_eq!(listed(&s), [(cap::MSI, 0x50)]);
    let s = space(true, 0x08, &[(0x08, cap::MSI, 0)]);
    assert!(listed(&s).is_empty());
}

#[test]
fn a_read_that_fails_ends_the_list() {
    let s = space(true, 0x50, &[(0x50, cap::MSI, 0x90), (0x90, cap::VENDOR, 0)]);
    let found: Vec<u8> =
        Capabilities::new(|offset| (offset < 0x80).then(|| s[offset as usize])).map(|c| c.id).collect();
    assert_eq!(found, [cap::MSI]);
}

#[test]
fn accesses_stay_inside() {
    assert_eq!(inside(4, 4, 8), Some(4..8));
    assert_eq!(inside(8, 0, 8), Some(8..8));
    assert_eq!(inside(5, 4, 8), None);
    assert_eq!(inside(usize::MAX, 2, 8), None);
    assert_eq!(inside(2, usize::MAX, usize::MAX), None);
}
