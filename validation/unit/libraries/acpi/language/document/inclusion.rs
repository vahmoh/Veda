// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that included files take the place of their terms, however they are nested.

use acpi::foundation::error::{Error, Result};
use acpi::foundation::writer::Writer;
use acpi::language::document::diagnostic::{Diagnostic, Problem};
use acpi::language::document::inclusion::include;
use acpi::language::document::program::Program;

use crate::Randomness;

fn files(path: &str, writer: &mut Writer<'_>) -> Result<()> {
    let content = match path {
        "empty" => "",
        "one" => "first",
        "two" => "Include (\"one\") second",
        "comment" => "third // ends without a line",
        "self" => "Include (\"self\")",
        "pair" => "Include (\"empty\") Include (\"empty\")",
        "device.asl" => "Device (DEV1) { Include (\"address.asl\") }",
        "address.asl" => "Name (_ADR, 0x1234)",
        "folder\\file" => "backslash",
        "é" => "ü",
        "broken" => return writer.append(&[0xFF]),
        "large" => return writer.append(&[b'x'; 200]),
        _ => return Err(Error::Unsupported),
    };
    writer.append(content.as_bytes())
}

fn expand(source: &str) -> core::result::Result<String, Diagnostic> {
    let mut memory = [0; 128];
    include(source, &mut memory, files).map(String::from)
}

#[test]
fn terms_give_way_to_files() {
    for (source, expected) in [
        ("", ""),
        ("nothing to do", "nothing to do"),
        ("Include (\"one\")", "first\n"),
        ("a Include (\"one\") b", "a first\n b"),
        ("a include(\"one\")b", "a first\nb"),
        ("INCLUDE /* odd */ ( // very\n \"one\" /**/ )", "first\n"),
        ("Include/**/(/**/\"one\"/**/)", "first\n"),
        ("Include (\"two\")", "first\n second\n"),
        ("Include (\"empty\")Include (\"empty\")", "\n\n"),
        (
            "Include (\"comment\") b",
            "third // ends without a line\n b",
        ),
        ("Include (\"folder\\file\")", "backslash\n"),
        ("Include (\"é\") ß", "ü\n ß"),
        ("Include (\"pair\")", "\n \n\n"),
        ("\"\\\\\" Include (\"one\")", "\"\\\\\" first\n"),
    ] {
        assert_eq!(expand(source).as_deref(), Ok(expected), "{source}");
    }
}

#[test]
fn everything_else_is_kept() {
    for source in [
        "// Include (\"one\")",
        "/* Include (\"one\") */",
        "\"Include (\\\"one\\\")\"",
        "\"\\\" Include (\"one\")\"",
        "Including (\"one\")",
        "_Include (\"one\")",
        "Include2 (\"one\")",
        "Include",
        "Include (",
        "Include (\"one\"",
        "Include (\"one",
        "Include (\"one\",)",
        "Include (one)",
        "Include (\"",
        "/* never closed Include (\"one\")",
        "\"never closed Include (",
        "/",
        "/*",
        "/*/ Include (\"one\")",
        "\\",
        "ünïcödé",
    ] {
        assert_eq!(expand(source).as_deref(), Ok(source), "{source}");
    }
}

#[test]
fn failures_are_located() {
    let failure = |position, problem| Err(Diagnostic { position, problem });
    let unsupported = Problem::Invalid(Error::Unsupported);
    let invalid = Problem::Invalid(Error::InvalidText);
    assert_eq!(expand("ab Include (\"none\")"), failure(3, unsupported));
    assert_eq!(expand("a Include (\"broken\")"), failure(2, invalid));
    assert_eq!(
        expand("a Include (\"large\")"),
        failure(2, Problem::OutOfMemory)
    );
    assert_eq!(expand(&"x".repeat(129)), failure(0, Problem::OutOfMemory));
    assert_eq!(expand(&"x".repeat(128)), Ok("x".repeat(128)));
    let mut memory = [0; 1000];
    let endless = include("Include (\"self\")", &mut memory, files).map(String::from);
    assert_eq!(endless, failure(0, Problem::NestedTooDeeply));
}

#[test]
fn nesting_is_counted_exactly() {
    let depth = |deepest: u32| {
        let mut memory = [0; 4096];
        let load = |path: &str, writer: &mut Writer<'_>| {
            let number: u32 = path.parse().unwrap();
            if number < deepest {
                let next = number + 1;
                writer
                    .append(format!("Include (\"{next}\") Include (\"{deepest}\")").as_bytes())?;
            }
            Ok(())
        };
        include("Include (\"1\") Include (\"1\")", &mut memory, load).map(str::len)
    };
    assert_eq!(depth(64), Ok(6 * 64 - 3));
    assert_eq!(depth(65).unwrap_err().problem, Problem::NestedTooDeeply);
}

#[test]
fn programs_can_be_assembled_from_files() {
    let source = "DefinitionBlock (\"\", \"SSDT\", 2, \"\", \"\", 1) { Include (\"device.asl\") }";
    let mut memory = [0; 256];
    let text = include(source, &mut memory, files).unwrap();
    let mut memory = [0; 4096];
    let program = Program::parse(text, &(), &mut memory).unwrap();
    assert_eq!(program.inspect().count(), 0);
    let mut memory = [0; 4096];
    assert!(Program::parse(source, &(), &mut memory).is_err());
}

#[test]
fn noise_always_ends() {
    let pieces = [
        "Include",
        "(",
        ")",
        "\"",
        "\"one\"",
        "\"pair\"",
        "\"two\"",
        " ",
        "\n",
        "/*",
        "*/",
        "//",
        "\\",
        "x",
        "Include (\"pair\")",
        "Include (\"two\")",
        "é",
    ];
    let mut randomness = Randomness::new(3);
    for _ in 0..5000 {
        let count = randomness.below(24);
        let source: String = (0..count)
            .map(|_| pieces[randomness.below(pieces.len())])
            .collect();
        let mut memory = [0; 200];
        let size = randomness.below(201);
        match include(&source, &mut memory[..size], files) {
            Ok(text) => assert!(text.len() <= size),
            Err(diagnostic) => assert!(diagnostic.position <= size),
        }
    }
}
