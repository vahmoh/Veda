// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of spelled numbers, seen through everything that reads or writes digits.

use acpi::foundation::identifier::{CompressedIdentifier, UniversallyUniqueIdentifier};
use acpi::foundation::name::Segment;

use crate::{run, translate};

fn is_accepted(number: &str) -> bool {
    let source =
        format!("DefinitionBlock (\"\", \"SSDT\", 2, \"\", \"\", 0) {{ Name (A, {number}) }}");
    translate(&source).is_ok()
}

#[test]
fn a_whole_number_consists_of_digits_alone() {
    for number in ["0", "7", "007", "0xF", "0XaB", "18446744073709551615"] {
        assert!(is_accepted(number), "{number}");
    }
    for number in [
        "08",
        "0x",
        "0xG",
        "1A",
        "1_000",
        "18446744073709551616",
        "0x10000000000000000",
        "02000000000000000000000",
    ] {
        assert!(!is_accepted(number), "{number}");
    }
}

#[test]
fn leading_digits_count_until_something_else_follows() {
    for (text, expected) in [
        ("12", "0xC"),
        ("12AB", "0xC"),
        ("0x12AB", "0x12AB"),
        ("0x12ABXY", "0x12AB"),
        ("0xffffffffffffffff", "0xFFFFFFFFFFFFFFFF"),
        ("", "0x0"),
        ("0x", "0x0"),
        ("x", "0x0"),
    ] {
        assert_eq!(run(&format!("Return (ToInteger (\"{text}\"))")), expected);
    }
}

#[test]
fn digits_count_as_long_as_their_number_fits() {
    for (text, expected) in [
        ("18446744073709551615", "0xFFFFFFFFFFFFFFFF"),
        ("18446744073709551616", "0x1999999999999999"),
        ("184467440737095516150", "0xFFFFFFFFFFFFFFFF"),
        ("0xFFFFFFFFFFFFFFFF0", "0xFFFFFFFFFFFFFFFF"),
        ("0x123456789ABCDEF01", "0x123456789ABCDEF0"),
        ("0x0000000000000000000000012", "0x12"),
    ] {
        assert_eq!(run(&format!("Return (ToInteger (\"{text}\"))")), expected);
    }
}

#[test]
fn hexadecimal_digits_are_capitals() {
    assert_eq!(Segment::numbered(b'Q', 0x9A).bytes(), *b"_Q9A");
    assert_eq!(Segment::numbered(b'E', 0xF0).bytes(), *b"_EF0");
    let identifier = CompressedIdentifier::parse("ABCDEF9").unwrap();
    assert_eq!(identifier.characters(), *b"ABCDEF9");
    assert_eq!(run("Return (ToHexString (0xABCDEF9))"), "\"0xABCDEF9\"");
}

#[test]
fn pairs_of_digits_are_bytes() {
    let text = "00010203-0405-0607-0809-0a0B0c0Dfeff";
    let identifier = UniversallyUniqueIdentifier::parse(text).unwrap();
    assert_eq!(identifier.to_string(), text.to_lowercase());
    for wrong in ["0g", "g0", " 1", "+1", "é"] {
        assert!(UniversallyUniqueIdentifier::parse(&text.replace("0a", wrong)).is_err());
    }
}
