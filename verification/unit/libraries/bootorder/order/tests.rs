// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bootorder::order`.

extern crate std;

use std::string::String;
use std::vec::Vec;

use super::*;

fn order(numbers: &[u16]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

fn after(before: &[u16], number: u16, first: bool) -> Vec<u16> {
    let mut out = [0u8; 64];
    let written = placed(&order(before), number, first, &mut out).unwrap();
    numbers(&out[..written]).collect()
}

#[test]
fn veda_goes_first_or_last_and_nothing_else_moves() {
    // Windows, then Ubuntu, then the network.
    assert_eq!(after(&[0, 3, 1], 4, true), [4, 0, 3, 1]);
    assert_eq!(after(&[0, 3, 1], 4, false), [0, 3, 1, 4]);
    // Already there: moved to the front, or left where it is.
    assert_eq!(after(&[0, 4, 1], 4, true), [4, 0, 1]);
    assert_eq!(after(&[0, 4, 1], 4, false), [0, 4, 1]);
    assert_eq!(after(&[4, 0, 1], 4, true), [4, 0, 1]);
    // An order that names it twice names it once afterwards.
    assert_eq!(after(&[4, 0, 4], 4, true), [4, 0]);
    assert_eq!(after(&[0, 4, 4], 4, false), [0, 4]);
    // A computer that starts nothing yet.
    assert_eq!(after(&[], 0, true), [0]);
    assert_eq!(after(&[], 0, false), [0]);
    // Half a number at the end is dropped.
    let mut out = [0u8; 8];
    assert_eq!(placed(&[1, 0, 9], 2, false, &mut out), Some(4));
    assert_eq!(out[..4], [1, 0, 2, 0]);
}

#[test]
fn an_order_without_room_is_not_cut_short() {
    let before = order(&[0, 3, 1]);
    for room in 0..8 {
        assert_eq!(placed(&before, 4, true, &mut [0u8; 8][..room]), None, "{room}");
        assert_eq!(placed(&before, 4, false, &mut [0u8; 8][..room]), None, "{room}");
    }
    assert_eq!(placed(&before, 4, true, &mut [0u8; 8]), Some(8));
}

#[test]
fn options_are_named_by_their_numbers() {
    let text = |number: u16| String::from_utf16(&name(number)[..8]).unwrap();
    assert_eq!(text(0), "Boot0000");
    assert_eq!(text(0x1F), "Boot001F");
    assert_eq!(text(0xABCD), "BootABCD");
    assert_eq!(name(7)[8], 0);

    assert_eq!(free(|_| false), Some(0));
    assert_eq!(free(|n| n < 3 || n == 4), Some(3));
    assert_eq!(free(|_| true), None);
}
