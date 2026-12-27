// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::name`.

use super::*;

#[test]
fn names_are_lower_case_and_short() {
    for good in ["a", "libgreet", "gtk+", "python3.15", "0ad", "x-y.z+1"] {
        assert_eq!(Name::parse(good).unwrap().as_str(), good);
    }
    let long = "a".repeat(limits::NAME + 1);
    for bad in ["", "Hello", "-x", ".x", "+x", "a b", "a/b", "a_b", "../x", "é", long.as_str()] {
        assert!(Name::parse(bad).is_err(), "{bad:?}");
    }
    assert!(Name::parse(&"a".repeat(limits::NAME)).is_ok());
    assert!(BadName("Hello".into()).to_string().contains("'Hello' is not a package's name"));
}

#[test]
fn repositories_have_plainer_names() {
    for good in ["system", "veda-testing", "r2"] {
        assert!(is_repository_name(good), "{good}");
    }
    for bad in ["", "System", "-x", "a.b", "a+b", "a b", &"r".repeat(REPOSITORY_NAME + 1)] {
        assert!(!is_repository_name(bad), "{bad:?}");
    }
}
