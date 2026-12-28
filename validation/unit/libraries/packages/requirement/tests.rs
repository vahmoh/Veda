// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::requirement`.

use super::*;

fn r(text: &str) -> Requirement {
    Requirement::parse(text).unwrap()
}

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn n(text: &str) -> Name {
    Name::parse(text).unwrap()
}

#[test]
fn requirements_read_and_write_alike() {
    for (text, written) in [
        ("libgreet", "libgreet"),
        ("  libgreet  ", "libgreet"),
        ("libgreet (>= 1.2)", "libgreet (>= 1.2)"),
        ("libgreet(>=1.2,<2)", "libgreet (>= 1.2, < 2)"),
        ("a (= 1:1.0-1)", "a (= 1:1.0-1)"),
        ("a (<= 3, > 1, != 2)", ""),
    ] {
        match Requirement::parse(text) {
            Ok(req) => assert_eq!(req.to_string(), written, "{text}"),
            Err(e) => assert!(written.is_empty(), "{text}: {e}"),
        }
    }
}

#[test]
fn malformed_requirements_say_why() {
    for (text, why) in [
        ("", "not a package's name"),
        ("Libgreet", "not a package's name"),
        ("a >= 1", "constraints in parentheses"),
        ("a (>= 1", "constraints in parentheses"),
        ("a ((>= 1))", "do not nest"),
        ("a (1.0)", "each constraint begins with"),
        ("a (>= x)", "not a version"),
        ("a ()", "each constraint begins with"),
        ("a (>1, >2, >3, >4, >5)", "at most 4 constraints"),
    ] {
        let e = Requirement::parse(text).unwrap_err();
        assert!(e.to_string().contains(why), "{text}: {e}");
    }
}

#[test]
fn constraints_bound_versions() {
    let req = r("libgreet (>= 1.2, < 2)");
    for (version, allowed) in [("1.1", false), ("1.2", true), ("1.10", true), ("2~rc1", true), ("2", false)] {
        assert_eq!(req.allows(&v(version)), allowed, "{version}");
    }
    assert!(req.met_by(&n("libgreet"), &v("1.5")));
    assert!(!req.met_by(&n("libgreeter"), &v("1.5")));
    assert!(r("a").allows(&v("0")));
    for (op, version, allowed) in [("<", "1", false), ("<=", "1", true), ("=", "1.0", false), (">", "0.9", true)] {
        assert_eq!(r(&alloc::format!("a ({op} {version})")).allows(&v("1")), allowed, "{op} {version}");
    }
}

#[test]
fn provisions_meet_requirements_by_their_versions() {
    let versioned = Provision::parse("greeter (= 1.5)").unwrap();
    let bare = Provision::parse("greeter").unwrap();
    assert_eq!(versioned.to_string(), "greeter (= 1.5)");
    assert!(r("greeter").met_by_provision(&versioned) && r("greeter").met_by_provision(&bare));
    assert!(r("greeter (>= 1)").met_by_provision(&versioned));
    assert!(!r("greeter (>= 2)").met_by_provision(&versioned));
    // A provision without a version tells nothing a constraint checks.
    assert!(!r("greeter (>= 1)").met_by_provision(&bare));
    assert!(!r("other").met_by_provision(&versioned));
    for bad in ["greeter (>= 1)", "greeter (= 1, = 2)", "Greeter"] {
        assert!(Provision::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn requirements_travel_as_strings() {
    let req = r("libgreet (>= 1.2, < 2)");
    let text = serde_json::to_string(&req).unwrap();
    assert_eq!(text, "\"libgreet (>= 1.2, < 2)\"");
    assert_eq!(serde_json::from_str::<Requirement>(&text).unwrap(), req);
    assert!(serde_json::from_str::<Requirement>("\"a (\"").is_err());
}
