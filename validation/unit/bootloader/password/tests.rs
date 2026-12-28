// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bootloader::password`.

use encryption::password::check;

use super::*;

/// Presses the keys of `text`, one after the other; what the last did.
fn typed(password: &mut Typed, text: &str) -> Pressed {
    text.encode_utf16().map(|character| password.press(0, character)).last().unwrap_or(Pressed::Nothing)
}

#[test]
fn a_password_is_typed_key_by_key() {
    let mut password = Typed::new();
    // Nothing to take back or to enter yet, and no key is a character
    // that has none.
    for (scan_code, character) in [(0, BACKSPACE), (SCAN_DELETE, 0), (0, ENTER), (0, LINE_FEED), (1, 0), (0, 0)] {
        assert_eq!(password.press(scan_code, character), Pressed::Nothing, "{scan_code}, {character}");
    }
    assert_eq!(typed(&mut password, "Ab 1~"), Pressed::Changed);
    assert_eq!((password.text(), password.length()), ("Ab 1~", 5));
    // Each of the three takes one back.
    for (scan_code, character, left) in [(0, BACKSPACE, "Ab 1"), (0, DELETE, "Ab "), (SCAN_DELETE, 0, "Ab")] {
        assert_eq!(password.press(scan_code, character), Pressed::Changed);
        assert_eq!(password.text(), left);
    }
    // What was taken back is not there any more.
    assert_eq!(password.bytes[2..5], [0; 3]);
    assert_eq!(typed(&mut password, "c"), Pressed::Changed);
    assert_eq!(password.press(0, ENTER), Pressed::Entered);
    assert_eq!(password.press(0, LINE_FEED), Pressed::Entered);
    assert_eq!(password.press(SCAN_ESCAPE, 0), Pressed::Escape);
    assert_eq!(password.text(), "Abc");
    password.clear();
    assert_eq!((password.text(), password.length()), ("", 0));
    assert_eq!(password.bytes, [0; MOST]);
}

/// What no password has is not taken, and nothing more than there is
/// room for.
#[test]
fn only_what_a_password_can_have_is_typed() {
    let mut password = Typed::new();
    for character in (0..=u16::MAX).filter(|&character| !(0x20..0x7F).contains(&character)) {
        assert_eq!(password.press(0, character), Pressed::Nothing, "{character:#x}");
    }
    assert_eq!(typed(&mut password, &"a".repeat(MOST)), Pressed::Changed);
    assert_eq!(typed(&mut password, "b"), Pressed::Nothing);
    assert_eq!(password.text(), "a".repeat(MOST));
    assert_eq!(check(password.text()), Ok(()));
    assert_eq!(password.press(0, BACKSPACE), Pressed::Changed);
    assert_eq!(password.length(), MOST - 1);
}
