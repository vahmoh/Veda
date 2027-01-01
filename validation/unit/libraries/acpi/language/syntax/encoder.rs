// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the exact bytes of headers, numbers, names and packages, and of all places.

use acpi::bytecode::assembly::{Invocation, Package};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::language::document::diagnostic::Problem;

use crate::{
    assemble, block, compile, device, invoke, method, name, path, problems, rewrite, seal,
    translate, translations,
};

#[test]
fn headers_are_complete() {
    let table = translate(&block("Noop"));
    let mut expected =
        Vec::from(*b"DSDT\x25\0\0\0\x02\0VENDORPRODUCT\0\x01\0\0\0ACPI\x01\0\0\0\xA3");
    let sum = expected
        .iter()
        .fold(0_u8, |sum, byte| sum.wrapping_add(*byte));
    expected[9] = sum.wrapping_neg();
    assert_eq!(table, Ok(expected));
    let source = "DefinitionBlock (\"\", \"OEM1\", 0xFF, \"\", \"A\", 0xFFFFFFFF) {}";
    let table = translate(source).unwrap();
    assert_eq!(table[..9], *b"OEM1\x24\0\0\0\xFF");
    assert_eq!(
        table[10..28],
        *b"\0\0\0\0\0\0A\0\0\0\0\0\0\0\xFF\xFF\xFF\xFF"
    );
}

#[test]
fn headers_have_limits() {
    for (header, position) in [
        ("\"\", \"TOO\", 2, \"\", \"\", 1", 4),
        ("\"\", \"LARGE\", 2, \"\", \"\", 1", 4),
        ("\"\", \"SSDT\", 256, \"\", \"\", 1", 12),
        ("\"\", \"SSDT\", 2, \"SEVENTH\", \"\", 1", 15),
        ("\"\", \"SSDT\", 2, \"\", \"NINE LONG\", 1", 19),
        ("\"\", \"SSDT\", 2, \"\", \"\", 0x100000000", 23),
    ] {
        let start = "DefinitionBlock (";
        let refused = translate(&format!("{start}{header}) {{}}")).unwrap_err();
        assert_eq!(refused.problem, Problem::ValueOutOfRange, "{header}");
        assert_eq!(refused.position, start.len() + position, "{header}");
    }
}

#[test]
fn numbers_are_as_short_as_possible() {
    for (number, code) in [
        ("0", &[0x00][..]),
        ("1", &[0x01]),
        ("2", &[0x0A, 0x02]),
        ("0xFF", &[0x0A, 0xFF]),
        ("0x100", &[0x0B, 0x00, 0x01]),
        ("0xFFFF", &[0x0B, 0xFF, 0xFF]),
        ("0x10000", &[0x0C, 0x00, 0x00, 0x01, 0x00]),
        ("0xFFFFFFFF", &[0x0C, 0xFF, 0xFF, 0xFF, 0xFF]),
        ("0x100000000", &[0x0E, 0, 0, 0, 0, 1, 0, 0, 0]),
        (
            "0xFFFFFFFFFFFFFFFE",
            &[0x0E, 0xFE, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
        ),
        ("0xFFFFFFFFFFFFFFFF", &[0xFF]),
        ("Zero", &[0x00]),
        ("One", &[0x01]),
        ("Ones", &[0xFF]),
    ] {
        let code = [&[0xA4], code].concat();
        assert_eq!(compile(&format!("Return ({number})")), code, "{number}");
    }
}

#[test]
fn names_have_five_prefixes() {
    for (name, code) in [
        ("\\", &b"\\\0"[..]),
        ("\\ABCD", b"\\ABCD"),
        ("^^A", b"^^A___"),
        ("AB.CD", b"\x2EAB__CD__"),
        ("^AB.CD", b"^\x2EAB__CD__"),
        ("\\A.B.C", b"\\\x2F\x03A___B___C___"),
    ] {
        let code = [&[0x10], &[u8::try_from(code.len() + 1).unwrap()], code].concat();
        assert_eq!(compile(&format!("Scope ({name}) {{}}")), code, "{name}");
    }
}

#[test]
fn packages_have_four_sizes_of_length() {
    for (count, prefix) in [
        (0, 1),
        (54, 1),
        (55, 2),
        (4000, 2),
        (4085, 2),
        (4086, 3),
        (1_048_564, 3),
        (1_048_565, 4),
    ] {
        let text = "x".repeat(count);
        let code = compile(&format!("Method (MAIN) {{ Return (\"{text}\") }}"));
        let length = prefix + 5 + 3 + count;
        let mut encoded = vec![u8::try_from(length % 64).unwrap()];
        if prefix > 1 {
            let bytes = (length / 16).to_le_bytes();
            encoded[0] = u8::try_from((prefix - 1) * 64 + length % 16).unwrap();
            encoded.extend(&bytes[..prefix - 1]);
        }
        let start = [&[0x14], &encoded[..], b"MAIN\0\xA4\x0D"].concat();
        assert_eq!(
            code,
            [&start[..], text.as_bytes(), &[0]].concat(),
            "{count}"
        );
    }
}

#[test]
fn contents_are_kept_in_order() {
    let [a, b] = [Token::Local(0), Token::Argument(6)];
    let call = |arguments| Invocation {
        method: path("ABCD"),
        arguments,
    };
    translations! {
        "" => (),
        "Local0 = Arg6" => Operation::Store.of((b, a)),
        "Debug = Revision" => Operation::Store.of((Token::Revision, Token::Debug)),
        "ABCD (Local0, Arg6) ABCD (Arg6, Local0)" => (call((a, b)), call((b, a))),
        "Name (AB, 1) Scope (\\) { Name (CD, 2) } Name (EF, 3)" => {
            let inner = Operation::Scope.of((path("\\"), name("CD", 2_u8)));
            (name("AB", 1_u8), inner, name("EF", 3_u8))
        },
    }
}

#[test]
fn machine_code_keeps_the_calls_it_was_read_with() {
    let calls = (invoke("FUNC", (1_u8,)), name("FUNC", 2_u8));
    let terms = (method("FUNC", 1, ()), device("DEV0", calls));
    let table = seal(*b"DSDT", 2, &assemble(terms));
    assert_eq!(rewrite(&table, &()), Ok(table));
}

#[test]
fn empty_names_only_stand_where_names_are_expected() {
    let empty = path("");
    translations! {
        "Scope (.) {Alias (., SAME) Load (., Local0)}" => {
            let alias = Operation::Alias.of((empty, path("SAME")));
            let load = Operation::Load.of((empty, Token::Local(0)));
            Operation::Scope.of((empty, (alias, load)))
        },
    }
    problems! {
        "Debug = ." => MisplacedTerm,
        "Local0 = Package (.) {}" => MisplacedTerm,
        "Local0 = Package () {.}" => MisplacedTerm,
        "ObjectType (., Local0)" => TooManyArguments,
        "RefOf (.)" => MisplacedTerm,
        ". = 1" => MisplacedTerm,
        "Local0 = Add (1, 2, .)" => MisplacedTerm,
        "Method (MAIN, 1) {. (1)}" => MisplacedTerm,
        "Method (MAIN) {.}" => MisplacedTerm,
    }
}

#[test]
fn elements_may_be_computed() {
    translations! {
        "Method (MTHD, 1) {} Name (NUMB, 1)
            Name (LIST, Package () {NUMB + 1, Local0, Arg6, Debug, Revision, MTHD (2) + 1, 1 + 2, MTHD})" => {
            let sum = |left, right| Operation::Add.of((left, right));
            let elements = (
                sum(path("NUMB"), 1_u8),
                Token::Local(0),
                Token::Argument(6),
                Token::Debug,
                Token::Revision,
                Operation::Add.of((invoke("MTHD", (2_u8,)), 1_u8)),
                3_u8,
                path("MTHD"),
            );
            (method("MTHD", 1, ()), name("NUMB", 1_u8), name("LIST", Package(elements)))
        },
        "Local0 = Package () {Local1++, Package () {Local2}}" => {
            let row = Package((Token::Local(2),));
            let elements = (Operation::Increment.of((Token::Local(1),)), row);
            Operation::Store.of((Package(elements), Token::Local(0)))
        },
    }
    problems! {
        "Method (MTHD, 1) {} Local0 = Package () {MTHD (1)}" => MisplacedTerm,
        "Local0 = Package () {Sleep (1)}" => MisplacedTerm,
        "Local0 = Package () {Name (ABCD, 1)}" => MisplacedTerm,
        "Local0 = Package () {Noop}" => MisplacedTerm,
    }
}

#[test]
fn places_accept_what_belongs_there() {
    problems! {
        "Add (Noop, 1)" => MisplacedTerm,
        "Add (1, Break)" => MisplacedTerm,
        "Name (ABCD, Name (EFGH, 1))" => MisplacedTerm,
        "Return (Method (ABCD) {})" => MisplacedTerm,
        "Local0 = Device (ABCD) {}" => MisplacedTerm,
        "ABCD (1, 2, 3, 4, 5, 6, 7, 8)" => TooManyArguments,
        "Name (ABCD, 1) ABCD (2)" => NotCallable,
        "Method (ABCD, 7) {} ABCD (1, 2, 3, 4, 5, 6)" => WrongArgumentCount,
        "Method (ABCD, 7) {} Local0 = ABCD" => WrongArgumentCount,
    }
}
