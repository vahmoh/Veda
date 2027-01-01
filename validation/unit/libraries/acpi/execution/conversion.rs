// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the implicit and explicit conversions between integers, strings and buffers.

use acpi::bytecode::assembly::{Buffer, Package, Term};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::Local;
use acpi::foundation::error::Error;

use crate::{Laboratory, evaluate, give, method, outcomes, price, run_with, seal, store};

#[test]
fn explicit_conversions_follow_the_specification() {
    outcomes! {
        Operation::ToHexadecimalString.of((0x1234_u64,)) => "\"0x1234\"",
        Operation::ToHexadecimalString.of((Buffer(&[1, 2, 255]),)) => "\"0x01,0x02,0xFF\"",
        Operation::ToHexadecimalString.of(("text",)) => "\"text\"",
        Operation::ToDecimalString.of((1234_u64,)) => "\"1234\"",
        Operation::ToDecimalString.of((u64::MAX,)) => "\"18446744073709551615\"",
        Operation::ToDecimalString.of((Buffer(&[9, 10, 99, 100, 200, 255]),)) =>
            "\"9,10,99,100,200,255\"",
        Operation::ToDecimalString.of((Buffer(&[]),)) => "\"\"",
        Operation::ToInteger.of(("1234",)) => "0x4D2",
        Operation::ToInteger.of(("0x1234",)) => "0x1234",
        Operation::ToInteger.of((" 42",)) => "0x2A",
        Operation::ToInteger.of(("seven",)) => "0x0",
        Operation::ToInteger.of(("99999999999999999999",)) => "0x8AC7230489E7FFFF",
        Operation::ToInteger.of((Buffer(&[1, 2]),)) => "0x201",
        Operation::ToInteger.of((Buffer(&[1, 2, 3, 4, 5, 6, 7, 8, 9]),)) => "0x807060504030201",
        Operation::ToInteger.of((Buffer(&[]),)) => "0x0",
        Operation::ToBuffer.of(("ab",)) => "Buffer([61, 62, 00])",
        Operation::ToBuffer.of(("",)) => "Buffer([])",
        Operation::ToBuffer.of((0x0102_u64,)) => "Buffer([02, 01, 00, 00, 00, 00, 00, 00])",
        Operation::ToString.of((Buffer(b"abc\0def"), u64::MAX)) => "\"abc\"",
        Operation::ToString.of((Buffer(b"abcdef"), 2_u64)) => "\"ab\"",
        Operation::ToString.of((Buffer(b"abcdef"), 0_u64)) => "\"\"",
    }
}

#[test]
fn integers_convert_implicitly() {
    outcomes! {
        Operation::Add.of(("10", 1_u64)) => "0x11",
        Operation::Add.of(("0x10", 1_u64)) => "0x11",
        Operation::Add.of(("", 1_u64)) => "0x1",
        Operation::Add.of(("12Z4", 1_u64)) => "0x13",
        Operation::Add.of(("0x", 1_u64)) => "0x1",
        Operation::Add.of(("0xZ", 1_u64)) => "0x1",
        Operation::Add.of((" \t\r\n\x0C2F", 1_u64)) => "0x30",
        Operation::Add.of(("2 F", 1_u64)) => "0x3",
        Operation::Add.of(("00000000000000000000001F", 1_u64)) => "0x20",
        Operation::Add.of((Buffer(&[0x34, 0x12]), 1_u64)) => "0x1235",
        Operation::Add.of((Buffer(&[]), 1_u64)) => "0x1",
        Operation::Add.of(("FFFFFFFFFFFFFFFFF", 0_u64)) => "0xFFFFFFFFFFFFFFFF",
        Operation::Add.of((Package((1_u64,)), 1_u64)) => "UnexpectedType",
    }
}

#[test]
fn strings_convert_implicitly() {
    outcomes! {
        Operation::Concatenate.of(("a", 0x1F_u64)) => "\"a000000000000001F\"",
        Operation::Concatenate.of(("a", Buffer(&[1, 0xAB]))) => "\"a01 AB\"",
        Operation::Concatenate.of(("a", "b")) => "\"ab\"",
    }
}

#[test]
fn comparisons_convert_the_second_operand() {
    outcomes! {
        Operation::LogicalEqual.of((16_u64, "10")) => "0xFFFFFFFFFFFFFFFF",
        Operation::LogicalEqual.of(("0000000000000010", 16_u64)) => "0xFFFFFFFFFFFFFFFF",
        Operation::LogicalEqual.of(("abc", "abc")) => "0xFFFFFFFFFFFFFFFF",
        Operation::LogicalLess.of(("abc", "abd")) => "0xFFFFFFFFFFFFFFFF",
        Operation::LogicalLess.of(("ab", "abc")) => "0xFFFFFFFFFFFFFFFF",
        Operation::LogicalGreater.of(("b", "abc")) => "0xFFFFFFFFFFFFFFFF",
        Operation::LogicalEqual.of((Buffer(&[0x61, 0]), "a")) => "0xFFFFFFFFFFFFFFFF",
        Operation::LogicalEqual.of((Buffer(&[1]), Buffer(&[1, 0]))) => "0x0",
        Operation::LogicalEqual.of((Package((1_u64,)), 1_u64)) => "UnexpectedType",
    }
}

fn evaluate_narrowly(value: impl Term) -> String {
    Laboratory::with_revision(1, method("MAIN", 0, give(value))).call("MAIN", &[])
}

#[test]
fn old_tables_compute_with_thirty_two_bits() {
    assert_eq!(evaluate_narrowly(u64::MAX), "0xFFFFFFFF");
    let sum = Operation::Add.of((0xFFFF_FFFF_u64, 2_u64));
    assert_eq!(evaluate_narrowly(sum), "0x1");
    let text = Operation::Concatenate.of(("", 1_u64));
    assert_eq!(evaluate_narrowly(text), "\"00000001\"");
    let buffer = Operation::ToBuffer.of((1_u64,));
    assert_eq!(evaluate_narrowly(buffer), "Buffer([01, 00, 00, 00])");
}

#[test]
fn unset_operands_count_as_zero() {
    outcomes! {
        Operation::Add.of((Local(0), 1_u64)) => "0x1",
        Operation::ToBuffer.of((Local(0),)) => "Buffer([00, 00, 00, 00, 00, 00, 00, 00])",
        Operation::ToHexadecimalString.of((Local(0),)) => "\"0x0\"",
        Operation::LogicalEqual.of((Local(0), 0_u64)) => "0xFFFFFFFFFFFFFFFF",
        Operation::Concatenate.of(("a", Operation::Add.of((Local(0), 1_u64)))) =>
            "\"a0000000000000001\"",
    }
}

#[test]
fn handles_count_as_true() {
    let table = seal(*b"SSDT", 2, &[]);
    let bytes: Vec<_> = table.iter().map(u8::to_string).collect();
    let terms = format!(
        "Name (DATA, Buffer () {{{}}}) Name (HAND, 0)",
        bytes.join(", ")
    );
    let ones = "0xFFFFFFFFFFFFFFFF";
    for (body, expected) in [
        ("Return (Local0 & 0x1234)", "0x1234"),
        ("Return (Local0 == Ones)", ones),
        ("Return (Local0 != 0)", ones),
        ("Return (0 < Local0)", ones),
        ("Return (\"FFFFFFFFFFFFFFFF\" == Local0)", ones),
        ("Return (Local0 == \"FFFFFFFFFFFFFFFF\")", ones),
        ("If (Local0) {Return (1)} Return (2)", "0x1"),
        ("Return (!Local0)", "0x0"),
        ("Return (ToInteger (Local0))", ones),
        ("Return (ToHexString (Local0))", "\"0xFFFFFFFFFFFFFFFF\""),
        (
            "Return (ToDecimalString (Local0))",
            "\"18446744073709551615\"",
        ),
        (
            "Return (Concatenate (\"handle \", Local0))",
            "\"handle FFFFFFFFFFFFFFFF\"",
        ),
        (
            "Return (ToBuffer (Local0))",
            "Buffer([FF, FF, FF, FF, FF, FF, FF, FF])",
        ),
        ("Return (ObjectType (Local0))", "0xF"),
    ] {
        let body = format!("Load (DATA, Local0) {body}");
        assert_eq!(run_with(&terms, &body), expected, "{body}");
        let body = body.replace("Local0", "HAND");
        assert_eq!(run_with(&terms, &body), expected, "{body}");
    }
}

#[test]
fn explicit_conversions_replace_the_type_of_their_target() {
    let body = (
        Operation::Name.of(("TEXT", "abc")),
        Operation::ToInteger.of(("77", "TEXT")),
        store(Operation::ObjectType.of(("TEXT",)), Local(0)),
        give(Local(0)),
    );
    assert_eq!(evaluate(body), "0x1");
}

#[test]
fn numbers_fit_the_width_of_their_table() {
    let convert = |text| evaluate_narrowly(Operation::ToInteger.of((text,)));
    assert_eq!(convert("4294967295"), "0xFFFFFFFF");
    assert_eq!(convert("4294967296"), "0x19999999");
    assert_eq!(convert("0x123456789"), "0x12345678");
    let add = |text| evaluate_narrowly(Operation::Add.of((text, 0_u64)));
    assert_eq!(add("FFFFFFFF"), "0xFFFFFFFF");
    assert_eq!(add("123456789"), "0x12345678");
}

#[test]
fn empty_buffers_convert_to_nothing() {
    let terms = "Name (EMPT, Buffer (0) {})";
    for (value, expected) in [
        ("Concatenate (EMPT, \"ab\")", "Buffer([61, 62, 00])"),
        ("Concatenate (\"ab\", EMPT)", "\"ab\""),
        ("Concatenate (EMPT, EMPT)", "Buffer([])"),
        ("ToHexString (EMPT)", "\"\""),
        ("ToDecimalString (EMPT)", "\"\""),
        ("ToString (EMPT)", "\"\""),
        ("ToString (EMPT, 5)", "\"\""),
        ("ToBuffer (EMPT)", "Buffer([])"),
        ("ToBuffer (\"\")", "Buffer([])"),
        ("Mid (EMPT, 0, 5)", "Buffer([])"),
        ("SizeOf (EMPT)", "0x0"),
        ("EMPT == \"\"", "0xFFFFFFFFFFFFFFFF"),
        ("\"\" == EMPT", "0xFFFFFFFFFFFFFFFF"),
        ("ToInteger (EMPT)", "0x0"),
        ("EMPT + 1", "0x1"),
        ("5 + EMPT", "0x5"),
        (
            "Concatenate (5, EMPT)",
            "Buffer([05, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00])",
        ),
        ("0 == EMPT", "0xFFFFFFFFFFFFFFFF"),
        ("!EMPT", "0xFFFFFFFFFFFFFFFF"),
    ] {
        let body = format!("Return ({value})");
        assert_eq!(run_with(terms, &body), expected, "{value}");
    }
}

#[test]
fn only_explicit_conversions_report_damaged_numbers() {
    let faults = |body: &str| {
        let mut laboratory = Laboratory::from_source(&format!("Method (MAIN) {{{body}}}"));
        laboratory.call("MAIN", &[]);
        let faults = laboratory.host.faults.iter();
        faults.map(|fault| fault.error).collect::<Vec<_>>()
    };
    for text in ["12", "0x12", " 7", "7 ", "0", "18446744073709551615"] {
        assert_eq!(
            faults(&format!("Local0 = ToInteger (\"{text}\")")),
            [],
            "{text}"
        );
    }
    for text in [
        "",
        " ",
        "x",
        "0x",
        "18446744073709551616",
        "-1",
        "7 apples",
        "12AB",
        "0x0x12",
        "0x12.",
    ] {
        assert_eq!(
            faults(&format!("Local0 = ToInteger (\"{text}\")")),
            [Error::ValueOutOfRange],
            "{text}"
        );
        let implicit = format!("Local0 = \"{text}\" + 1");
        assert_eq!(faults(&implicit), [], "{text}");
    }
    let explicit = "Local0 = ToInteger (Buffer (0) {})";
    assert_eq!(faults(explicit), [Error::ValueOutOfRange]);
    for sound in [
        "Local0 = Buffer (0) {} + 1",
        "Local0 = ToInteger (5)",
        "Local0 = ToInteger (Buffer () {5})",
        "Local0 = ToInteger (Buffer (9) {5})",
    ] {
        assert_eq!(faults(sound), [], "{sound}");
    }
}

#[test]
fn numbers_in_texts_cost_their_length() {
    let read = |length: usize| {
        price(&format!(
            "Name (TEXT, \"{}\") Method (MAIN) {{Local0 = TEXT + 1}}",
            "0".repeat(length)
        ))
    };
    let difference = read(16_000) - read(0);
    assert!((1000..1100).contains(&difference), "{difference}");
}

#[test]
fn comparisons_cost_their_length() {
    let compare = |left, right| {
        price(&format!(
            "Method (MAIN) {{
                Local0 = Buffer (16000) {{}}
                Local1 = Buffer (16000) {{}}
                Return ({left} == {right})
            }}"
        ))
    };
    let difference = compare("Local0", "Local1") - compare("0", "1");
    assert!((900..1100).contains(&difference), "{difference}");
}
