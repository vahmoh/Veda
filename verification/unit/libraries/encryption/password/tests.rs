// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `encryption::password`.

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

#[test]
fn a_password_is_long_enough_and_can_be_typed() {
    assert_eq!(check("12345678"), Ok(()));
    assert_eq!(check(" ~ aB3$ "), Ok(()));
    assert_eq!(check(&"a".repeat(MOST)), Ok(()));
    assert_eq!(check(""), Err(Unfit::TooShort));
    assert_eq!(check("1234567"), Err(Unfit::TooShort));
    assert_eq!(std::format!("{}", Unfit::TooShort), "Type at least 8 characters.");
    assert_eq!(check(&"a".repeat(MOST + 1)), Err(Unfit::TooLong));
    for other in ["passwörter", "password\n", "password\u{7F}", "pass\u{A0}word", "пароль12"] {
        assert_eq!(check(other), Err(Unfit::NotTypable), "{other:?}");
    }
}

#[test]
fn a_password_is_taken_once_it_is_typed_twice() {
    let hint = |password, again| hint(password, again).map(|hint| (hint.text, hint.is_mistake));
    let unfinished = |text: &str| Some((text.to_string(), false));
    let mistake = |text: &str| Some((text.to_string(), true));
    assert_eq!(hint("", ""), unfinished("Type a password."));
    assert_eq!(hint("", "anything"), unfinished("Type a password."));
    assert_eq!(hint("seven c", ""), unfinished("Type at least 8 characters."));
    assert_eq!(hint("seven c", "seven c"), unfinished("Type at least 8 characters."));
    assert_eq!(hint("eight ch", ""), unfinished("Type the same password again."));
    assert_eq!(hint("eight ch", "eight c"), unfinished("Type the same password again."));
    assert_eq!(hint("eight ch", "eight ch"), None);
    for again in ["eight cH", "eight ch ", "x"] {
        assert_eq!(hint("eight ch", again), mistake("The two passwords are not the same."), "{again}");
    }
    assert!(hint("passwörter", "passwörter").is_some_and(|(_, is_mistake)| is_mistake));
    let long = "a".repeat(MOST);
    assert_eq!(hint(&long, &long), None);
    let longer = "a".repeat(MOST + 1);
    assert_eq!(hint(&longer, &longer), mistake("Type at most 128 characters."));
}
