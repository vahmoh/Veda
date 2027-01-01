// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of firmware text: hostile bytes print safely, and padding never matters.

use acpi::foundation::error::Error;
use acpi::foundation::text::{FixedText, Text, WideText};

use crate::assert_round_trip;

#[test]
fn wide_text_survives_broken_encodings() {
    let mut memory = [0xFF; 16];
    let text = WideText::encode("a\u{1F600}\n", &mut memory).unwrap();
    assert_eq!(text.bytes(), b"a\0\x3D\xD8\x00\xDE\n\0\0\0");
    assert_eq!(text, "a\u{1F600}\n");
    assert_eq!(text, *"a\u{1F600}\n");
    assert_eq!(text.to_string(), "a\u{1F600}\\u{a}");
    assert_eq!(format!("{text:?}"), "\"a\u{1F600}\\u{a}\"");
    assert_eq!(text.units().count(), 5);
    let broken = WideText::new(b"\x3D\xD8b\0c");
    assert_eq!(broken, "\u{FFFD}b");
    assert_eq!(assert_round_trip::<WideText<'_>>(b"\x3D\xD8b\0c"), broken);
    assert_eq!(WideText::default(), "");
    let outcome = WideText::encode("too long", &mut memory);
    assert_eq!(outcome, Err(Error::InsufficientSpace));
}

#[test]
fn hostile_bytes_print_safely() {
    let text = Text::new(b"ok\x1B[2J\0\xFF");
    assert_eq!(text.to_string(), "ok\\x1B[2J\\x00\\xFF");
    assert_eq!(format!("{text:?}"), "\"ok\\x1B[2J\\x00\\xFF\"");
    assert_eq!(text.as_str(), None);
    assert_eq!(text.length(), 8);
    assert_eq!(text.until_terminator(), "ok\x1B[2J");
    assert_eq!(Text::from("plain").as_str(), Some("plain"));
    assert_eq!(Text::from("plain"), *"plain");
    assert_eq!(
        Text::new(b"no terminator").until_terminator(),
        "no terminator"
    );
}

#[test]
fn fixed_text_is_padded_with_spaces() {
    let text = FixedText::<8>::parse("OEM").unwrap();
    assert_eq!(text.bytes(), *b"OEM     ");
    assert_eq!(
        (text.to_string(), format!("{text:?}")),
        ("OEM".to_owned(), "\"OEM\"".to_owned())
    );
    assert_eq!(FixedText::new(*b"OEM\0\0 \0\0").trimmed(), "OEM");
    assert_eq!(FixedText::<4>::default().trimmed(), "");
    assert_eq!(
        assert_round_trip::<FixedText<4>>(b"A\0BC").trimmed(),
        Text::new(b"A\0BC")
    );
    assert_eq!(FixedText::<2>::parse("ABC"), Err(Error::InvalidText));
    assert_eq!(FixedText::<9>::parse("\n"), Err(Error::InvalidText));
    assert_eq!(FixedText::<9>::parse("A\nB"), Err(Error::InvalidText));
    assert_eq!(FixedText::<9>::parse("é"), Err(Error::InvalidText));
}
