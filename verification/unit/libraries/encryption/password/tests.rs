// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `encryption::password`.

use super::*;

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
