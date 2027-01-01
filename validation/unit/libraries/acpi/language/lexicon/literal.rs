// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of text literals: every escape sequence, every character and what is none.

use acpi::bytecode::operation::Operation;
use acpi::foundation::text::Text;

use crate::{assemble, assert_canonical, block, compile, path, problems, translate, translations};

#[test]
fn escapes_stand_for_single_characters() {
    let escaped = Text::new(b"\x07\x08\x09\x0A\x0B\x0C\x0D\"'\\");
    translations! {
        r#"Name (TEXT, "")"# => Operation::Name.of((path("TEXT"), "")),
        r#"Name (TEXT, "a b/*c*/")"# => Operation::Name.of((path("TEXT"), "a b/*c*/")),
        r#"Name (TEXT, "\a\b\t\n\v\f\r\"\'\\")"# => {
            Operation::Name.of((path("TEXT"), escaped))
        },
        r#"Name (TEXT, "\x41\x4a\x0AB")"# => {
            Operation::Name.of((path("TEXT"), Text::new(b"AJ\nB")))
        },
        r#"Name (TEXT, "\101\1018\12\0018")"# => {
            Operation::Name.of((path("TEXT"), Text::new(b"AA8\n\x018")))
        },
        r#"Name (TEXT, "\xFF\377")"# => {
            Operation::Name.of((path("TEXT"), Text::new(b"\xFF\xFF")))
        },
        r#"Name (TEXT, "\1011\0101")"# => {
            Operation::Name.of((path("TEXT"), Text::new(b"A1\x081")))
        },
    }
}

#[test]
fn every_plain_character_stands_for_itself() {
    for character in 0x01..=0x7F_u8 {
        let text = [character];
        let source = format!("Name (TEXT, \"{}\")", char::from(character));
        if matches!(character, b'"' | b'\\') {
            assert!(translate(&block(&source)).is_err());
        } else {
            let expected = Operation::Name.of((path("TEXT"), Text::new(&text)));
            assert_eq!(compile(&source), assemble(expected), "{source}");
        }
    }
}

#[test]
fn characters_are_only_escaped_where_they_must_be() {
    for text in ["it's", "50% {/*}", r#"\a\b\t\n\v\f\r\"\\"#, r"\x01\x7F\xFF"] {
        assert_canonical(&format!("Name (TEXT, \"{text}\")"));
    }
}

#[test]
fn impossible_characters_are_refused() {
    problems! {
        r#"Name (TEXT, "\q")"# => InvalidEscape,
        r#"Name (TEXT, "\x")"# => InvalidEscape,
        r#"Name (TEXT, "\x0")"# => InvalidEscape,
        r#"Name (TEXT, "\0")"# => InvalidEscape,
        r#"Name (TEXT, "\400")"# => InvalidEscape,
        r#"Name (TEXT, "é")"# => InvalidEscape,
        r#"Name (TEXT, "\")"# => UnterminatedText,
        "Name (TEXT, \"\0\")" => InvalidEscape,
    }
}
