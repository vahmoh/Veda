// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of copies, moves and searches within slices, seen through what is built on them.

use acpi::foundation::text::FixedText;
use acpi::language::document::definition::Definition;
use acpi::language::document::inclusion::include;
use acpi::language::document::program::Program;

use crate::run;

#[test]
fn copies_end_with_the_shorter_side() {
    assert_eq!(FixedText::<4>::parse("AB").unwrap().bytes(), *b"AB  ");
    assert_eq!(run("Return (ToInteger (Buffer () {1, 2}))"), "0x201");
    let long = "Return (ToInteger (Buffer () {1, 2, 3, 0, 0, 0, 0, 0, 9}))";
    assert_eq!(run(long), "0x30201");
}

#[test]
fn overlapping_moves_keep_their_content() {
    let source = "Include (\"a\") The rest is much longer than the term.";
    for length in 0..100 {
        let content = "x".repeat(length);
        let mut memory = vec![0; source.len() + length];
        let text = include(source, &mut memory, |_, writer| {
            writer.append(content.as_bytes())
        });
        let expected = format!("{content}\n The rest is much longer than the term.");
        assert_eq!(text, Ok(expected.as_str()));
    }
}

#[test]
fn a_mark_needs_all_of_its_characters() {
    let mut memory = vec![0; 1 << 16];
    for (comment, is_finished) in [
        ("/**/", true),
        ("/***/", true),
        ("/*/ */", true),
        ("/* * / */", true),
        ("/*/", false),
        ("/* * /", false),
        ("/*", false),
    ] {
        let program = format!("DefinitionBlock (\"\", \"SSDT\", 2, \"\", \"\", 0) {comment} {{}}");
        let outcome = Program::parse(&program, &(), &mut memory);
        assert_eq!(outcome.is_ok(), is_finished, "{comment}");
        let table = format!("Signature : \"TEST\" {comment}\nUINT8 : 1");
        let outcome = Definition::parse(&table, &mut memory);
        assert_eq!(outcome.is_ok(), is_finished, "{comment}");
        let source = format!("{comment} Include (\"a\")");
        let text = include(&source, &mut memory, |_, writer| writer.append(b"b"));
        assert_eq!(text.unwrap().ends_with("b\n"), is_finished, "{comment}");
    }
}
