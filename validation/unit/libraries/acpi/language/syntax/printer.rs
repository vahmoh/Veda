// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that printed programs read well and mean exactly what they were made from.

use acpi::bytecode::assembly::{Buffer, Package, Term};
use acpi::bytecode::attribute::{AccessType, FieldFlags, UpdateRule};
use acpi::bytecode::field::FieldEntry;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::language::document::program::Program;

use crate::{
    Chaos, Laboratory, assemble, assert_canonical, device, encode, give, invoke, is_faithful,
    method, name, path, print, print_terms, seal, store, translate, unit, used_memory, write,
};

fn assert_text(terms: &impl Term, expected: &str) {
    let text = print_terms(terms);
    assert_eq!(text, expected);
    let source = format!("DefinitionBlock (\"\", \"DSDT\", 2, \"\", \"\", 0) {{{text}}}");
    let table = translate(&source).unwrap();
    assert_eq!(table[36..], assemble(terms), "{text}");
}

#[test]
fn headers_are_spelled_out() {
    let mut table = seal(*b"SSDT", 2, &[]);
    table[10..36].copy_from_slice(b"ACPI\0\0T\"BLE\xE9\0\0\x26\0\0\0INTL\x01\0\0\x20");
    table[9] = 0;
    assert_eq!(
        print(&table, &()),
        "DefinitionBlock (\"\", \"SSDT\", 2, \"ACPI\", \"T\\\"BLE\\xE9\", 0x26) {}\n"
    );
}

#[test]
fn numbers_show_their_size() {
    for (value, text) in [
        (0, "0"),
        (9, "9"),
        (10, "0x0A"),
        (0xFF, "0xFF"),
        (0x100, "0x0100"),
        (0xFFFF, "0xFFFF"),
        (0x1_0000, "0x00010000"),
        (0xFFFF_FFFF, "0xFFFFFFFF"),
        (0x1_0000_0000, "0x0000000100000000"),
        (u64::MAX - 1, "0xFFFFFFFFFFFFFFFE"),
        (u64::MAX, "Ones"),
    ] {
        assert_text(&give(value), &format!("Return ({text})"));
    }
}

#[test]
fn bodies_are_indented() {
    let inner = method("MAIN", 2, (give(1_u8), Operation::Break.of(())));
    let terms = device(
        "\\_SB.DEV0",
        (name("AAAA", 1_u8), inner, name("BBBB", 2_u8)),
    );
    assert_text(
        &terms,
        "\
Device (\\_SB.DEV0) {
    Name (AAAA, 1)

    Method (MAIN, 2) {
        Return (1)
        Break
    }

    Name (BBBB, 2)
}",
    );
}

#[test]
fn constants_keep_their_names() {
    let lines = [
        "Local0 = Revision",
        "Local0 = Ones",
        "Local0 = 1",
        "Local0 = 0",
    ];
    let lines = lines.map(|line| format!("    {line}\n")).concat();
    assert_canonical(&format!("Method (MAIN) {{\n{lines}}}"));
}

#[test]
fn defaults_stay_silent() {
    let method = |flags: u8| Operation::Method.of((path("MAIN"), flags, ()));
    for (flags, text) in [
        (0x00, "Method (MAIN) {}"),
        (0x07, "Method (MAIN, 7) {}"),
        (0x08, "Method (MAIN, 0, Serialized) {}"),
        (0xF1, "Method (MAIN, 1, NotSerialized, 0x0F) {}"),
        (0x3B, "Method (MAIN, 3, Serialized, 3) {}"),
    ] {
        assert_text(&method(flags), text);
    }
    let external = |kind: u8, count: u8| {
        let declaration = Operation::External.of((path("NAME"), kind, count));
        Operation::If.of((0_u8, declaration))
    };
    for (kind, count, text) in [
        (0, 0, "External (NAME)"),
        (6, 0, "External (NAME, DeviceObj)"),
        (
            8,
            2,
            "External (NAME, MethodObj, , {UnknownObj, UnknownObj})",
        ),
        (0, 1, "External (NAME, UnknownObj, , {UnknownObj})"),
        (0x20, 0, "External (NAME, 0x20)"),
    ] {
        assert_text(&external(kind, count), text);
    }
}

#[test]
fn chains_of_conditions_stay_flat() {
    let one = || give(1_u8);
    let condition = |local: u8| Operation::If.of((Token::Local(local), one()));
    let last = Operation::Else.of((one(),));
    let chain = Operation::Else.of(((condition(1), Operation::Else.of(((condition(2), last),))),));
    assert_text(
        &(condition(0), chain),
        "\
If (Local0) {
    Return (1)
} ElseIf (Local1) {
    Return (1)
} ElseIf (Local2) {
    Return (1)
} Else {
    Return (1)
}",
    );
    let nested = Operation::Else.of(((condition(1), one()),));
    let stray = || Operation::Else.of((one(),));
    assert_text(
        &(condition(0), nested, stray(), stray()),
        "\
If (Local0) {
    Return (1)
} Else {
    If (Local1) {
        Return (1)
    }
    Return (1)
}
Else {
    Return (1)
}
Else {
    Return (1)
}",
    );
    let more = Operation::Else.of(((condition(1), stray(), one()),));
    assert_text(
        &(condition(0), more),
        "\
If (Local0) {
    Return (1)
} Else {
    If (Local1) {
        Return (1)
    } Else {
        Return (1)
    }
    Return (1)
}",
    );
    let other = Operation::Else.of(((condition(1), one()),));
    assert_text(
        &(condition(0), other),
        "\
If (Local0) {
    Return (1)
} Else {
    If (Local1) {
        Return (1)
    }
    Return (1)
}",
    );
    let ambiguous = Operation::Else.of((condition(1),));
    assert_text(
        &(condition(0), ambiguous, stray()),
        "\
If (Local0) {
    Return (1)
} Else {
    If (Local1) {
        Return (1)
    }
}
Else {
    Return (1)
}",
    );
}

#[test]
fn declarations_are_gathered() {
    let external = |name: &'static str| Operation::External.of((path(name), 0_u8, 0_u8));
    let block = |names: (&'static str, &'static str)| {
        Operation::If.of((0_u8, (external(names.0), external(names.1))))
    };
    assert_text(
        &(block(("AAAA", "BBBB")), store(1_u8, path("CCCC"))),
        "External (AAAA)\nExternal (BBBB)\n\nCCCC = 1",
    );
    let condition = Operation::If.of((Token::Local(0), ()));
    let other = Operation::Else.of((block(("AAAA", "BBBB")),));
    assert_text(
        &(condition, other),
        "If (Local0) {} Else {\n    External (AAAA)\n    External (BBBB)\n}",
    );
    let guarded = (block(("AAAA", "BBBB")), Operation::Else.of(((),)));
    let table = seal(*b"DSDT", 2, &assemble(guarded));
    let text = print(&table, &());
    assert!(text.contains("If (0) {\n        External (AAAA)"), "{text}");
}

#[test]
fn packages_and_buffers_are_laid_out() {
    let row = Package((1_u8, "two", path("THRE"), 4_u8));
    assert_text(
        &name("DATA", row),
        "Name (DATA, Package () {1, \"two\", THRE, 4})",
    );
    let row = Package((1_u8, 2_u8, 3_u8, 4_u8, 5_u8, 6_u8, 7_u8, 8_u8));
    assert_text(
        &name("DATA", row),
        "Name (DATA, Package () {1, 2, 3, 4, 5, 6, 7, 8})",
    );
    let numbers = Package((1_u8, 2_u8, 3_u8, 4_u8, 5_u8, 6_u8, 7_u8, 8_u8, 9_u8));
    assert_text(
        &name("DATA", numbers),
        "Name (DATA, Package () {\n    1, 2, 3, 4, 5, 6, 7, 8,\n    9\n})",
    );
    let table = Package((Package((1_u8,)), 2_u8, Buffer(&[1])));
    assert_text(
        &name("DATA", table),
        "Name (DATA, Package () {\n    Package () {1},\n    2,\n    Buffer () {0x01}\n})",
    );
    assert_text(&name("DATA", Package(())), "Name (DATA, Package () {})");
    let count = Operation::Package.of((3_u8, 1_u8));
    assert_text(&name("DATA", count), "Name (DATA, Package (3) {1})");
    let variable = Operation::VariablePackage.of((Token::Local(0), 1_u8));
    assert_text(&give(variable), "Return (Package (Local0) {1})");
    let [first, second] = [Token::Local(0), Token::Argument(1)];
    let sum = Operation::Add.of((first, second));
    assert_text(
        &give(Package((sum, first, second, Token::Revision))),
        "Return (Package () {\n    Local0 + Arg1,\n    Local0,\n    Arg1,\n    Revision\n})",
    );
    let bytes: Vec<u8> = (0..17).collect();
    assert_text(
        &name("DATA", Buffer(&bytes)),
        "Name (DATA, Buffer () {
    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F,
    0x10
})",
    );
    assert_text(&name("DATA", Buffer(&[])), "Name (DATA, Buffer () {})");
    let size = Operation::Buffer.of((Token::Argument(0), &b"text\0"[..]));
    assert_text(&give(size), "Return (Buffer (Arg0) {\"text\"})");
    for text in ["four", "a text that is longer than one row of bytes"] {
        let bytes = [text.as_bytes(), &[0]].concat();
        let expected = format!("Name (DATA, Buffer () {{\"{text}\"}})");
        assert_text(&name("DATA", Buffer(&bytes)), &expected);
    }
    assert_text(
        &name("DATA", Buffer(b"abc\0")),
        "Name (DATA, Buffer () {0x61, 0x62, 0x63, 0x00})",
    );
    let empty = Operation::Buffer.of((8_u8, ()));
    assert_text(&give(empty), "Return (Buffer (8) {})");
}

#[test]
fn names_never_turn_into_words() {
    for (name, text) in [
        ("ZERO", ".ZERO"),
        ("ONES", ".ONES"),
        ("ONE", "ONE_"),
        ("ARG0", ".ARG0"),
        ("ARG7", "ARG7"),
        ("LOAD", ".LOAD"),
        ("ADD", "ADD_"),
        ("MOD", "MOD_"),
        ("IF", "IF__"),
        ("OFFS", "OFFS"),
        ("\\ZERO", "\\ZERO"),
        ("^ONES", "^ONES"),
        ("ONES.ZERO", "ONES.ZERO"),
        ("\\", "\\"),
        ("^", ".^"),
        ("^^^", ".^^^"),
        ("_", "_"),
        ("A___", "A"),
    ] {
        let name = path(name);
        assert_text(&give(name), &format!("Return ({text})"));
        assert_text(&store(name, name), &format!("{text} = {text}"));
        let call = Operation::Return.of((name,));
        assert_text(&(name, call), &format!("{text}\nReturn ({text})"));
    }
    let called = (
        method("LOAD", 1, ()),
        method("NOT", 0, ()),
        give(invoke("LOAD", (invoke("NOT", ()),))),
    );
    assert_text(
        &called,
        "Method (LOAD, 1) {}\n\nMethod (NOT) {}\n\nReturn (.LOAD (NOT_ ()))",
    );
}

#[test]
fn declared_names_are_only_disguised_as_values() {
    for (name, text) in [
        ("LOAD", "LOAD"),
        ("ADD", "ADD"),
        ("ZERO", ".ZERO"),
        ("ONE", "ONE_"),
        ("ARG6", ".ARG6"),
        ("^", "^"),
        ("^^^", "^^^"),
        ("\\", "\\"),
    ] {
        let scope = Operation::Scope.of((path(name), ()));
        assert_text(&scope, &format!("Scope ({text}) {{}}"));
    }
    let mut code = assemble(Operation::Scope.of((path("\\"), ())));
    code[2] = 0;
    code.truncate(3);
    code[1] = 2;
    let table = seal(*b"DSDT", 2, &code);
    let text = print(&table, &());
    assert!(text.contains("Scope (.) {}"), "{text}");
    assert_eq!(translate(&text).unwrap()[36..], code);
}

#[test]
fn fields_show_offsets() {
    let flags = FieldFlags {
        access: AccessType::DoubleWord,
        is_locked: true,
        update: UpdateRule::WriteAsZeros,
    };
    let entries = (
        FieldEntry::Gap { bits: 4 },
        unit("AAAA", 4),
        FieldEntry::Gap { bits: 24 },
        unit("B", 1),
        FieldEntry::Gap { bits: 14 },
        FieldEntry::Gap { bits: 0 },
        FieldEntry::Access {
            kind: AccessType::Buffer,
            attribute: 0x0B_u8.into(),
            length: 0x10,
        },
        FieldEntry::Access {
            kind: AccessType::Byte,
            attribute: 0_u8.into(),
            length: 0,
        },
        FieldEntry::Connection(path("GPIO")),
        unit("CCCC", 300),
    );
    assert_text(
        &Operation::Field.of((path("REGI"), flags, entries)),
        "\
Field (REGI, DWordAcc, Lock, WriteAsZeros) {
    , 4,
    AAAA, 4,
    Offset (4),
    B, 1,
    , 14,
    , 0,
    AccessAs (BufferAcc, AttribBytes (0x10)),
    AccessAs (ByteAcc),
    Connection (GPIO),
    CCCC, 300
}",
    );
}

#[test]
fn every_list_of_fields_starts_at_zero() {
    assert_canonical(
        "\
Field (REG0, AnyAcc, NoLock, Preserve) {
    AAAA, 8,
    Offset (4),
    BBBB, 8
}

Field (REG0, AnyAcc, NoLock, Preserve) {
    CCCC, 8,
    Offset (4),
    DDDD, 8
}

Name (EEEE, 1)
Name (FFFF, 1)",
    );
}

#[test]
fn identifiers_are_spelled_out() {
    assert_canonical(
        "\
Name (_HID, EisaId (\"PNP0C09\"))
Name (DATA, 0x090CD041)

Method (_CID) {
    Return (EisaId (\"PNP0C09\"))
}

Method (MAIN) {
    Return (0x090CD041)
}",
    );
}

#[test]
fn identifiers_are_recognized_through_two_conditions() {
    assert_canonical(
        "\
Method (_HID) {
    If (Timer) {
        If (Timer) {
            Return (EisaId (\"PNP0C09\"))
        }
    }
}",
    );
    assert_canonical(
        "\
Method (_HID) {
    If (Timer) {
        If (Timer) {
            If (Timer) {
                Return (0x090CD041)
            }
        }
    }
}",
    );
}

#[test]
fn deep_programs_stay_small() {
    let mut code = vec![0xA3];
    for _ in 0..2000 {
        let mut content = vec![0x60];
        content.extend(&code);
        let mut wrapped = vec![0xA2];
        wrapped.extend(encode(
            &acpi::bytecode::length::PackageLength::enclosing(content.len()).unwrap(),
        ));
        wrapped.extend(content);
        code = wrapped;
    }
    let table = seal(*b"DSDT", 2, &code);
    let mut memory = used_memory(1 << 22);
    let program = Program::decode(&table, &(), &mut memory).unwrap();
    let text = program.to_string();
    let indentations = text
        .lines()
        .map(|line| line.len() - line.trim_start().len());
    assert_eq!(indentations.max(), Some(32 * 4));
    let mut memory = used_memory(1 << 22);
    let again = Program::parse(&text, &(), &mut memory).unwrap();
    assert_eq!(write(&again)[36..], code);
}

#[test]
fn chaotic_programs_survive_as_text() {
    let mut survivors = 0;
    for seed in 0..500 {
        let table = seal(*b"DSDT", 2, &Chaos::new(seed).code(60));
        survivors += usize::from(is_faithful(&table, &()));
    }
    assert!(survivors > 150, "{survivors}");
}

#[test]
fn calls_into_other_tables_are_spelled_as_calls() {
    let mut laboratory = Laboratory::new(device("\\_SB.DEV0", method("HELP", 2, ())));
    let (machine, _) = laboratory.boot();
    let call = give(invoke("^HELP", (1_u8, path("DATA"))));
    let terms = Operation::Scope.of((path("\\_SB.DEV0"), method("MAIN", 0, call)));
    let table = seal(*b"SSDT", 2, &assemble(terms));
    assert!(print(&table, &machine).contains("Return (^HELP (1, DATA))"));
    assert!(print(&table, &()).contains("Return (^HELP)\n            1\n            DATA"));
    assert!(is_faithful(&table, &machine));
}
