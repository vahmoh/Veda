// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that diagnostics say what is wrong and where, in words and as errors of the library.

use acpi::Error;
use acpi::language::document::diagnostic::{Diagnostic, Problem};
use acpi::language::document::program::Program;

use crate::{block, translate, used_memory};

#[test]
fn positions_point_at_the_mistake() {
    for (terms, culprit) in [
        ("Name (DATA, 1)\nName (DATA, @)", "@"),
        ("Return (Add (1, 2, Local0, 4))", "4"),
        ("Name (GOOD, 1) Name (TOOLONG, 1)", "TOOLONG"),
        ("Name (DATA, Buffer () {1, 2, 256})", "256"),
        ("Mutex (MTX0, 99)", "99"),
        ("Method (MTH0, 2) {} MTH0 (1)", "MTH0 (1)"),
    ] {
        let source = block(terms);
        let diagnostic = translate(&source).unwrap_err();
        let expected = source.rfind(culprit);
        assert_eq!(Some(diagnostic.position), expected, "{terms}");
    }
}

#[test]
fn diagnostics_are_sentences_and_errors() {
    let diagnostic = Diagnostic {
        position: 7,
        problem: Problem::Expected("a name"),
    };
    assert_eq!(diagnostic.to_string(), "expected a name at byte 7");
    assert_eq!(
        Error::from(diagnostic),
        Error::InvalidSyntax { position: 7 }
    );
    let diagnostic = Diagnostic {
        position: 3,
        problem: Problem::Invalid(Error::ValueOutOfRange),
    };
    assert_eq!(Error::from(diagnostic), Error::ValueOutOfRange);
    assert!(diagnostic.to_string().ends_with(" at byte 3"));
}

#[test]
fn damage_is_located_once() {
    let mut memory = [0; 0x1000];
    let diagnostic = Program::decode(b"DSDT", &(), &mut memory).unwrap_err();
    let error = Error::from(diagnostic);
    assert_eq!(error.position(), Some(diagnostic.position));
    assert_eq!(diagnostic.to_string(), error.to_string());
    assert_eq!(diagnostic.to_string().matches("at byte").count(), 1);
}

#[test]
fn every_amount_of_memory_is_survived() {
    let source = block(
        "Switch (Local0) {Case (1) {Local1 = 2} Default {Local1 = 3}} Name (DATA, Buffer () {1, 2})",
    );
    let mut needed = 0;
    for length in 0..0x4000 {
        let mut memory = used_memory(length);
        match Program::parse(&source, &(), &mut memory) {
            Ok(_) => {
                needed = length;
                break;
            }
            Err(diagnostic) => {
                assert_eq!(diagnostic.problem, Problem::OutOfMemory);
                assert_eq!(Error::from(diagnostic), Error::InsufficientSpace);
            }
        }
    }
    assert!((1..0x4000).contains(&needed));
}
