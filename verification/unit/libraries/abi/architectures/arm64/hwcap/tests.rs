// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `abi::arm64::hwcap`.

use super::*;

#[test]
fn the_least_processor_has_floating_point_and_simd() {
    assert_eq!(of(&IdRegisters::default()), [0b11, 0]);
}

#[test]
fn half_precision_goes_with_its_unit() {
    let [first, _] = of(&IdRegisters { pfr0: 1 << 16 | 1 << 20, ..IdRegisters::default() });
    assert_eq!(first, 1 | 1 << 1 | 1 << 9 | 1 << 10);
    assert_eq!(of(&IdRegisters { pfr0: 0xF << 16 | 0xF << 20, ..IdRegisters::default() }), [0, 0]);
}

#[test]
fn a_field_shows_more_as_it_grows() {
    // AES alone, then with PMULL; SHA-256, then with SHA-512.
    let first = |isar0| of(&IdRegisters { isar0, ..IdRegisters::default() })[0];
    assert_eq!(first(1 << 4), 0b11 | 1 << 3);
    assert_eq!(first(2 << 4), 0b11 | 1 << 3 | 1 << 4);
    assert_eq!(first(1 << 12), 0b11 | 1 << 6);
    assert_eq!(first(2 << 12), 0b11 | 1 << 6 | 1 << 21);
}

#[test]
fn what_needs_the_kernel_is_not_told() {
    // All of it there, as far as the registers read.
    let everything = IdRegisters { pfr0: 0x1111_1111_1111_1111, pfr1: !0, isar0: !0, isar1: !0, mmfr2: !0 };
    let [first, second] = of(&everything);
    for bit in [11, 22, 30, 31] {
        assert_eq!(first & 1 << bit, 0, "HWCAP bit {bit}");
    }
    for bit in [1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 17] {
        assert_eq!(second & 1 << bit, 0, "HWCAP2 bit {bit}");
    }
}

#[test]
fn features_of_the_second_word_are_there() {
    let id = IdRegisters { isar0: 1 << 60, isar1: 1 << 52, ..IdRegisters::default() };
    assert_eq!(of(&id)[1], 1 << 13 | 1 << 16);
}
