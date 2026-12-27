// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `driver_virtual_machine::functions`.

use alloc::vec;

use super::*;

#[test]
fn memory_of_a_function_is_found_in_the_guest() {
    // A card: its registers in BAR 0, its memory in BAR 1.
    let bars = || [(0u8, 0xA000_0000u64, 0x100_0000u64), (1, 0x60_0000_0000, 0x1000_0000)].into_iter();
    let placed = [(0u8, 0xC000_0000u64), (1, 0x20_0000_0000)];
    // The firmware's picture, some way into the card's memory.
    assert_eq!(in_guest(bars(), &placed, 0x60_0100_0000, 0x7E_9000), Some(0x20_0100_0000));
    assert_eq!(in_guest(bars(), &placed, 0xA000_0000, 0x100_0000), Some(0xC000_0000));
    // Past a BAR's end, in no BAR, or in one the guest does not have.
    assert_eq!(in_guest(bars(), &placed, 0x60_0FFF_F000, 0x2000), None);
    assert_eq!(in_guest(bars(), &placed, 0x8000_0000, 0x1000), None);
    assert_eq!(in_guest(bars(), &placed[..1], 0x60_0100_0000, 0x1000), None);
    assert_eq!(in_guest(bars(), &placed, u64::MAX - 0xFFF, 0x2000), None);
}

#[test]
fn bars_are_aligned_below_4_gib_first() {
    let mut w = Windows { low: 0xC000_0000..0xC010_0000, high: (128 << 30)..(256 << 30), free: Vec::new() };
    assert_eq!(w.place(0x1000, true), Some(0xC000_0000));
    // Naturally aligned: past the first page.
    assert_eq!(w.place(0x10000, false), Some(0xC001_0000));
    // A 64-bit BAR that does not fit below goes above.
    assert_eq!(w.place(0x100000, false), Some(128 << 30));
    // A 32-bit one does not go anywhere then.
    assert_eq!(w.place(0x100000, true), None);
    assert_eq!(w.place(1 << 63, false), None);
}

#[test]
fn functions_keep_their_place_on_bus_0_with_their_siblings() {
    // 00:02.0 (a GPU), 00:1f.3 (audio) with its device's function 0,
    // 00:1f.0, and 03:00.0 (behind a bridge).
    let places = places(&[(0, 2, 0), (0, 0x1f, 3), (0, 0x1f, 0), (3, 0, 0)]);
    assert_eq!(
        places,
        vec![Some((2 << 3, false)), Some((0x1f << 3 | 3, true)), Some((0x1f << 3, true)), Some((1 << 3, false))]
    );
    // Without its function 0 a function goes where there is room.
    assert_eq!(super::places(&[(0, 0x1f, 3)]), vec![Some((1 << 3, false))]);
}

#[test]
fn the_bus_holds_31_devices() {
    let many: Vec<(u8, u8, u8)> = (0..40).map(|b| (b + 1, 0, 0)).collect();
    let places = places(&many);
    assert_eq!(places.iter().filter(|p| p.is_some()).count(), 31);
    assert_eq!(places[30], Some((31 << 3, false)));
    assert_eq!(places[31], None);
}

#[test]
fn a_function_has_as_many_msis_as_its_capabilities_say() {
    assert_eq!(messages(None, None), 0);
    // MSI: one, then 2^MMC, at most 32.
    assert_eq!(messages(Some(0x0080), None), 1);
    assert_eq!(messages(Some(0x0086), None), 8);
    assert_eq!(messages(Some(0x000E), None), 32);
    // MSI-X: its table's entries.
    assert_eq!(messages(None, Some(0x0000)), 1);
    assert_eq!(messages(Some(0x0080), Some(0x8007)), 8);
    assert_eq!(messages(None, Some(0xFFFF)), 2048);
}
