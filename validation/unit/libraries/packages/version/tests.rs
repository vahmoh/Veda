// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::version`.

use alloc::format;
use alloc::vec::Vec;

use super::*;

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

#[test]
fn versions_have_three_parts() {
    let full = v("2:1.2.3~rc1-4");
    assert_eq!((full.epoch(), full.upstream(), full.revision()), (2, "1.2.3~rc1", "4"));
    let plain = v("1.0");
    assert_eq!((plain.epoch(), plain.upstream(), plain.revision()), (0, "1.0", ""));
    assert_eq!(v("0:7").upstream(), "7");
    assert_eq!(v("1.0-1").to_string(), "1.0-1");
}

#[test]
fn malformed_versions_are_refused() {
    let long = format!("1.{}", "0".repeat(limits::VERSION));
    for bad in [
        "", "a1", ".1", "1..x-", "1-", "-1", ":1", "1:", "x:1", "01:1", "1:2:3", "1-2-3", "1.0 ", "1,0", "1_0", "1/2",
        "é", &long,
    ] {
        assert!(Version::parse(bad).is_err(), "{bad:?}");
    }
    assert!(BadVersion("x".into()).to_string().contains("'x' is not a version"));
}

#[test]
fn versions_are_ordered_as_debian_orders_them() {
    // Each strictly before the next.
    let ascending = [
        "0.9", "1.0~~", "1.0~~a", "1.0~", "1.0~rc1", "1.0~rc2", "1.0", "1.0-1", "1.0-1.1", "1.0-2", "1.0-10", "1.0a",
        "1.0b", "1.0+b1", "1.0.1", "1.1", "1.2", "1.10", "1.10a", "2", "10", "2024.1", "1:0.1", "1:1.0", "2:0",
    ];
    let parsed: Vec<Version> = ascending.iter().map(|t| v(t)).collect();
    for (i, a) in parsed.iter().enumerate() {
        for (j, b) in parsed.iter().enumerate() {
            assert_eq!(a.cmp(b), i.cmp(&j), "{a} against {b}");
        }
    }
}

#[test]
fn leading_zeros_do_not_count() {
    assert_eq!(v("1.01"), v("1.1"));
    assert_eq!(v("1.0-0"), v("1.0"));
    assert_eq!(v("0:1.0"), v("1.0"));
    assert_eq!(v("007"), v("7"));
    assert_ne!(v("1.0"), v("1.0.0"));
    assert!(v("1.0") < v("1.0.0"));
}

#[test]
fn the_parts_compare_as_verrevcmp_does() {
    use Ordering::*;
    for (a, b, order) in [
        ("", "", Equal),
        ("", "0", Equal),
        ("~", "", Less),
        ("a", "", Greater),
        ("a", "b", Less),
        ("a", "+", Less),
        ("+", ".", Less),
        ("9", "10", Less),
        ("1a", "1", Greater),
        ("1~", "1", Less),
        ("123456789012345678901234567890", "123456789012345678901234567889", Greater),
    ] {
        assert_eq!(compare_parts(a, b), order, "{a:?} against {b:?}");
        assert_eq!(compare_parts(b, a), order.reverse(), "{b:?} against {a:?}");
    }
}

#[test]
fn versions_travel_as_strings() {
    let text = serde_json::to_string(&v("1:2.0-3")).unwrap();
    assert_eq!(text, "\"1:2.0-3\"");
    assert_eq!(serde_json::from_str::<Version>(&text).unwrap(), v("1:2.0-3"));
    assert!(serde_json::from_str::<Version>("\"x\"").is_err());
    assert!(serde_json::from_str::<Version>("12").is_err());
}
