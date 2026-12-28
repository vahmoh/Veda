// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compositor::keymap`.

use super::*;

#[test]
fn keys_type_their_characters() {
    let mut k = Keyboard::default();
    assert_eq!(k.process(keys::A, true, 0).text, "a");
    k.process(keys::LEFTSHIFT, true, 0);
    let out = k.process(keys::KEY_1, true, 0);
    assert_eq!((out.text.as_str(), out.modifiers), ("!", modifiers::SHIFT));
    k.process(keys::LEFTSHIFT, false, 0);
    k.process(keys::LEFTCTRL, true, 0);
    assert_eq!(k.process(keys::C, true, 0).text, "");
}

#[test]
fn a_held_key_repeats_until_it_is_released() {
    let mut k = Keyboard::default();
    k.process(keys::A, true, 0);
    assert_eq!(k.repeat_deadline(), Some(REPEAT_DELAY_NS));
    assert!(k.poll_repeat(REPEAT_DELAY_NS - 1).is_none());
    let out = k.poll_repeat(REPEAT_DELAY_NS).unwrap();
    assert!(out.repeat && out.pressed && out.text == "a");
    k.process(keys::A, false, REPEAT_DELAY_NS + 1);
    assert_eq!(k.repeat_deadline(), None);
}

#[test]
fn super_alone_is_a_tap() {
    let mut k = Keyboard::default();
    k.process(keys::LEFTMETA, true, 0);
    k.process(keys::LEFTMETA, false, 0);
    assert!(k.take_meta_tap(keys::LEFTMETA, false));
    k.process(keys::LEFTMETA, true, 0);
    k.process(keys::D, true, 0);
    k.process(keys::LEFTMETA, false, 0);
    assert!(!k.take_meta_tap(keys::LEFTMETA, false));
}
