// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `accounts::names`.

use super::*;
use std::string::ToString;

#[test]
fn login_names_are_portable() {
    for good in ["user", "alice", "bob-smith", "carol_2", "d", "a234567890123456789012345678901b"] {
        assert_eq!(check_name(good), Ok(()), "{good}");
    }
    for bad in [
        "",
        "Alice",
        "2pac",
        "-x",
        "_x",
        "al ice",
        "alice.",
        "ali/ce",
        "..",
        ".private",
        "élodie",
        "a2345678901234567890123456789012b",
    ] {
        assert_eq!(check_name(bad), Err(AccountError::InvalidName), "{bad:?}");
    }
    // The longest there may be.
    assert!(well_formed(&"a".repeat(MAX_NAME)) && !well_formed(&"a".repeat(MAX_NAME + 1)));
}

#[test]
fn the_systems_names_are_no_accounts() {
    for name in RESERVED {
        assert!(well_formed(name), "{name}");
        assert_eq!(check_name(name), Err(AccountError::ReservedName), "{name}");
    }
    // The first account's is not the system's.
    assert_eq!(check_name("user"), Ok(()));
}

#[test]
fn full_names_are_of_any_script_on_one_line() {
    for (typed, kept) in [
        ("Alice Lidell", "Alice Lidell"),
        ("  Bob   Smith \t", "Bob Smith"),
        ("Zoë", "Zoë"),
        ("山田 太郎", "山田 太郎"),
        ("محمد", "محمد"),
        ("Ἀριστοτέλης", "Ἀριστοτέλης"),
        ("A\u{2028}B", "A B"),
        ("👩\u{200D}💻 Dev", "👩\u{200D}💻 Dev"),
    ] {
        assert_eq!(full_name(typed).as_deref(), Ok(kept), "{typed:?}");
    }
    for bad in ["", "   ", "\n", "a\u{7}b", "evil\u{202E}txt.exe", "x\u{2066}y", "\u{0}"] {
        assert_eq!(full_name(bad), Err(AccountError::InvalidFullName), "{bad:?}");
    }
}

#[test]
fn full_names_have_a_length() {
    // Characters, not bytes: each of these is two, or four.
    assert!(full_name(&"é".repeat(MAX_FULL_NAME)).is_ok());
    assert_eq!(full_name(&"é".repeat(MAX_FULL_NAME + 1)), Err(AccountError::InvalidFullName));
    let widest = full_name(&"😀".repeat(MAX_FULL_NAME)).unwrap();
    assert_eq!(widest.len(), 4 * MAX_FULL_NAME);
}

#[test]
fn full_names_are_the_same_but_for_case() {
    assert!(same_full_name("Alice", "ALICE") && same_full_name("Ærøskøbing", "ærøskøbing"));
    assert!(same_full_name("İstanbul", "i\u{307}stanbul"));
    assert!(!same_full_name("Alice", "Alice B") && !same_full_name("Zoe", "Zoë"));
}

#[test]
fn login_names_are_suggested_for_full_names() {
    let none = |_: &str| false;
    for (full, name) in [
        ("Alice Lidell", "alice"),
        ("Zoë Saldaña", "zoe"),
        ("Jean-Luc Picard", "jean-luc"),
        ("O'Brien", "obrien"),
        ("Ærøskøbing", "aeroskobing"),
        ("Weiß", "weiss"),
        ("山田 太郎", "user"),
        ("山田 Taro", "taro"),
        ("007 Bond", "bond"),
        ("", "user"),
    ] {
        assert_eq!(suggest(full, none), name, "{full:?}");
    }
    // A name of the system's, or one taken, gets a number.
    assert_eq!(suggest("Admin", none), "admin2");
    let taken = |n: &str| ["alice", "alice2"].contains(&n);
    assert_eq!(suggest("Alice", taken), "alice3");
    // A long name makes room for its number.
    let long = "a".repeat(40);
    assert_eq!(suggest(&long, none), "a".repeat(MAX_NAME));
    let suggested = suggest(&long, |n| n == "a".repeat(MAX_NAME));
    assert_eq!(suggested, std::format!("{}2", "a".repeat(MAX_NAME - 1)));
    assert!(check_name(&suggested).is_ok());
    // However many are taken, what is suggested is a login name.
    assert!(well_formed(&suggest("Alice", |_| true)));
    assert_eq!(suggest("Bob", |n| n != "bob12"), "bob12".to_string());
}
