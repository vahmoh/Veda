// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `browser::keys`.

use super::*;

#[test]
fn keys_that_type_mean_what_they_type() {
    assert_eq!(key(30, "a", 0), Key { keycode: 38, keysym: 'a' as u32 });
    assert_eq!(key(30, "A", modifiers::SHIFT).keysym, 'A' as u32);
    assert_eq!(key(57, " ", 0).keysym, 0x20);
    // Another layout's character, and one beyond Latin-1.
    assert_eq!(key(26, "ü", 0).keysym, 0xfc);
    assert_eq!(key(18, "е", 0).keysym, 0x0100_0435);
    assert_eq!(key(18, "€", 0).keysym, 0x0100_20ac);
}

#[test]
fn keys_that_type_nothing_have_their_own() {
    assert_eq!(key(1, "\u{1b}", 0).keysym, 0xff1b);
    assert_eq!(key(28, "\r", 0).keysym, 0xff0d);
    assert_eq!(key(14, "", 0).keysym, 0xff08);
    assert_eq!(key(15, "\t", 0).keysym, 0xff09);
    assert_eq!(key(15, "", modifiers::SHIFT).keysym, 0xff09);
    assert_eq!(key(105, "", 0).keysym, 0xff51);
    assert_eq!(key(59, "", 0).keysym, 0xffbe);
    assert_eq!(key(88, "", 0).keysym, 0xffc9);
    assert_eq!(key(42, "", 0).keysym, 0xffe1);
    assert_eq!(key(1, "", 0).keycode, 9, "Escape is XKB's 9");
}

#[test]
fn shortcuts_mean_the_us_keyboard() {
    assert_eq!(key(46, "", modifiers::CTRL).keysym, 'c' as u32);
    assert_eq!(key(46, "", modifiers::CTRL | modifiers::SHIFT).keysym, 'C' as u32);
    assert_eq!(key(2, "", modifiers::CTRL | modifiers::SHIFT).keysym, '!' as u32);
    assert_eq!(key(53, "", modifiers::CTRL).keysym, '/' as u32);
    // A control character typed counts as nothing typed.
    assert_eq!(key(30, "\u{1}", modifiers::CTRL).keysym, 'a' as u32);
}

#[test]
fn the_keypad_types_digits_or_moves() {
    assert_eq!(key(71, "7", 0).keysym, 0xffb7);
    assert_eq!(key(71, "", 0).keysym, 0xff95);
    assert_eq!(key(83, ".", 0).keysym, 0xffae);
    assert_eq!(key(83, "", 0).keysym, 0xff9f);
    assert_eq!(key(96, "\r", 0).keysym, 0xff8d);
    assert_eq!(key(55, "*", 0).keysym, 0xffaa);
    assert_eq!(key(999, "", 0).keysym, VOID);
}
