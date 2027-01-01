// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the arithmetic, logical, textual and searching operators.

use acpi::bytecode::assembly::{Buffer, Package};
use acpi::bytecode::attribute::MatchOperator;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::{self, Local};
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;

use crate::{
    Laboratory, compile, describe, evaluate, give, locate, name, outcomes, path, runs, seal, store,
    trace,
};

const TRUE: &str = "0xFFFFFFFFFFFFFFFF";

#[test]
fn arithmetic_wraps_silently() {
    outcomes! {
        Operation::Add.of((u64::MAX, 2_u64)) => "0x1",
        Operation::Subtract.of((1_u64, 2_u64)) => "0xFFFFFFFFFFFFFFFF",
        Operation::Multiply.of((1_u64 << 63, 2_u64)) => "0x0",
        Operation::Divide.of((17_u64, 5_u64)) => "0x3",
        Operation::Divide.of((1_u64, 0_u64)) => "DivisionByZero",
        Operation::Modulo.of((17_u64, 5_u64)) => "0x2",
        Operation::Modulo.of((1_u64, 0_u64)) => "DivisionByZero",
    }
}

#[test]
fn bitwise_operators_cover_every_bit() {
    outcomes! {
        Operation::And.of((0b1100_u64, 0b1010_u64)) => "0x8",
        Operation::NotAnd.of((0b1100_u64, 0b1010_u64)) => "0xFFFFFFFFFFFFFFF7",
        Operation::Or.of((0b1100_u64, 0b1010_u64)) => "0xE",
        Operation::NotOr.of((0b1100_u64, 0b1010_u64)) => "0xFFFFFFFFFFFFFFF1",
        Operation::ExclusiveOr.of((0b1100_u64, 0b1010_u64)) => "0x6",
        Operation::Not.of((0_u64,)) => "0xFFFFFFFFFFFFFFFF",
        Operation::ShiftLeft.of((1_u64, 63_u64)) => "0x8000000000000000",
        Operation::ShiftLeft.of((1_u64, 64_u64)) => "0x0",
        Operation::ShiftRight.of((1_u64 << 63, 63_u64)) => "0x1",
        Operation::ShiftRight.of((u64::MAX, u64::MAX)) => "0x0",
        Operation::FindSetLeftBit.of((0_u64,)) => "0x0",
        Operation::FindSetLeftBit.of((0x10_u64,)) => "0x5",
        Operation::FindSetRightBit.of((0_u64,)) => "0x0",
        Operation::FindSetRightBit.of((0x18_u64,)) => "0x4",
    }
}

#[test]
fn logical_operators_return_all_ones() {
    outcomes! {
        Operation::LogicalAnd.of((1_u64, 2_u64)) => TRUE,
        Operation::LogicalAnd.of((1_u64, 0_u64)) => "0x0",
        Operation::LogicalOr.of((0_u64, 2_u64)) => TRUE,
        Operation::LogicalOr.of((0_u64, 0_u64)) => "0x0",
        Operation::LogicalNot.of((0_u64,)) => TRUE,
        Operation::LogicalNot.of((5_u64,)) => "0x0",
        Operation::LogicalNot.of((Operation::LogicalEqual.of((1_u64, 2_u64)),)) => TRUE,
        Operation::LogicalGreater.of((2_u64, 1_u64)) => TRUE,
        Operation::LogicalLess.of((2_u64, 1_u64)) => "0x0",
    }
}

#[test]
fn logical_operators_convert_every_operand() {
    runs! {
        "Local0 = \"12\" Return (Local0 && Buffer () {0, 1})" => "0xFFFFFFFFFFFFFFFF",
        "Local0 = \"zero\" Return (1 && Local0)" => "0x0",
        "Local0 = Package () {1} Return (0 && Local0)" => "UnexpectedType",
        "Local0 = Package () {1} Return (1 || Local0)" => "UnexpectedType",
        "Return (0 && Local0)" => "0x0",
        "Return (1 || Local0)" => "0xFFFFFFFFFFFFFFFF",
        "Local0 = Package () {1} Return (!Local0)" => "UnexpectedType",
        "Local0 = \"10\" Return (16 == Local0)" => "0xFFFFFFFFFFFFFFFF",
        "Local0 = Buffer () {1, 2} Return (Local0 < Buffer () {1, 3})" => "0xFFFFFFFFFFFFFFFF",
        "Local0 = \"b\" Return (Local0 > \"abc\")" => "0xFFFFFFFFFFFFFFFF",
        "Local0 = \"b\" Return (Local0 <= \"abc\")" => "0x0",
        "Local0 = \"same\" Return (Local0 == \"same\")" => "0xFFFFFFFFFFFFFFFF",
    }
}

#[test]
fn coded_decimals_convert_both_ways() {
    outcomes! {
        Operation::FromBinaryCodedDecimal.of((0x1234_u64,)) => "0x4D2",
        Operation::FromBinaryCodedDecimal.of((0x9999_9999_9999_9999_u64,)) => "0x2386F26FC0FFFF",
        Operation::FromBinaryCodedDecimal.of((0x1A_u64,)) => "ValueOutOfRange",
        Operation::ToBinaryCodedDecimal.of((1234_u64,)) => "0x1234",
        Operation::ToBinaryCodedDecimal.of((9_999_999_999_999_999_u64,)) => "0x9999999999999999",
        Operation::ToBinaryCodedDecimal.of((10_000_000_000_000_000_u64,)) => "ValueOutOfRange",
    }
}

#[test]
fn division_stores_both_results() {
    let body = (
        Operation::Divide.of((17_u64, 5_u64, Local(0), Local(1))),
        give(Operation::Add.of((Operation::Multiply.of((Local(1), 100_u64)), Local(0)))),
    );
    assert_eq!(evaluate(body), format!("{:#X}", 302));
}

#[test]
fn increment_and_decrement_return_the_new_value() {
    let body = (
        store(5_u64, Local(0)),
        Operation::Increment.of((Local(0),)),
        Operation::Increment.of((Local(0),)),
        give(Operation::Decrement.of((Local(0),))),
    );
    assert_eq!(evaluate(body), "0x6");
}

#[test]
fn increments_reach_the_end_of_every_reference() {
    let terms = "Name (NUMB, 5)
        Name (TEXT, \"0F\")
        Name (PACK, Package () {1, NUMB})
        Name (DATA, Buffer () {0xFF, 2})
        Name (LINK, 0)
        Method (NEXT, 1) {Arg0++ Return (Arg0)}
        Method (PASS, 1) {Return (NEXT (Arg0))}";
    for (body, expected) in [
        ("Increment (RefOf (NUMB)) Return (NUMB)", "0x6"),
        ("Local0 = RefOf (NUMB) Local0++ Return (NUMB)", "0x6"),
        ("Local0 = RefOf (NUMB) Local0-- Return (NUMB)", "0x4"),
        ("Local0 = RefOf (NUMB) Return (Local0++)", "0x6"),
        (
            "Local0 = RefOf (NUMB) Local1 = RefOf (Local0) Local1++ Return (NUMB)",
            "0x6",
        ),
        (
            "Local0 = 1 Local1 = RefOf (Local0) Local1++ Return (Local0)",
            "0x2",
        ),
        ("Increment (PACK [0]) Return (DerefOf (PACK [0]))", "0x2"),
        ("Increment (DATA [0]) Return (DATA)", "Buffer([00, 02])"),
        (
            "Local0 = DATA [1] Local0++ Return (DATA)",
            "Buffer([FF, 03])",
        ),
        ("NEXT (RefOf (NUMB)) Return (NUMB)", "0x6"),
        ("PASS (RefOf (NUMB)) Return (NUMB)", "0x6"),
        ("PASS (PACK [0]) Return (PACK)", "Package[0x2, 0x5]"),
        (
            "CopyObject (RefOf (NUMB), LINK) LINK++ Return (NUMB)",
            "0x6",
        ),
        (
            "Increment (RefOf (TEXT)) Return (TEXT)",
            "\"0000000000000010\"",
        ),
        (
            "Increment (RefOf (Local0)) Return (Local0)",
            "UninitializedValue",
        ),
        (
            "Local0 = RefOf (Local1) Local1 = RefOf (Local0) Local0++",
            "UnexpectedType",
        ),
    ] {
        assert_eq!(crate::run_with(terms, body), expected, "{body}");
    }
}

#[test]
fn fields_are_read_once_and_written_once() {
    let terms = "OperationRegion (REGS, SystemIO, 0x100, 0x10)
        Field (REGS, ByteAcc, NoLock, Preserve) {FLD0, 8}";
    for (body, value) in [("FLD0++", 1), ("FLD0--", 0xFF)] {
        let (_, journal) = trace(terms, body);
        let accesses = [
            "read Port { address: 256 } Byte = 0x0".to_owned(),
            format!("write Port {{ address: 256 }} Byte = {value:#X}"),
        ];
        assert_eq!(journal, accesses, "{body}");
    }
}

#[test]
fn concatenation_depends_on_the_first_operand() {
    outcomes! {
        Operation::Concatenate.of((1_u64, 2_u64)) =>
            "Buffer([01, 00, 00, 00, 00, 00, 00, 00, 02, 00, 00, 00, 00, 00, 00, 00])",
        Operation::Concatenate.of((1_u64, "2")) =>
            "Buffer([01, 00, 00, 00, 00, 00, 00, 00, 02, 00, 00, 00, 00, 00, 00, 00])",
        Operation::Concatenate.of((Buffer(&[1]), Buffer(&[2, 3]))) => "Buffer([01, 02, 03])",
        Operation::Concatenate.of((Buffer(&[1]), "a")) => "Buffer([01, 61, 00])",
        Operation::Concatenate.of(("a", Token::Debug)) => "\"a[Debug Object]\"",
        Operation::Concatenate.of(("\\_SB", "")) => "\"\\_SB\"",
    }
}

#[test]
fn names_of_types_take_part_in_concatenation() {
    let body = (
        Operation::Device.of(("DEV0", ())),
        give(Operation::Concatenate.of(("is ", path("DEV0")))),
    );
    assert_eq!(evaluate(body), "\"is [Device]\"");
    outcomes! {
        Operation::Concatenate.of(("is ", Local(0))) => "\"is [Uninitialized Object]\"",
        Operation::Concatenate.of((Local(0), 1_u64)) =>
            "\"[Uninitialized Object]0000000000000001\"",
        Operation::Concatenate.of((Buffer(&[1]), Local(0))) =>
            "Buffer([01, 5B, 55, 6E, 69, 6E, 69, 74, 69, 61, 6C, 69, 7A, 65, 64, 20, 4F, 62, 6A, \
            65, 63, 74, 5D, 00])",
        Operation::Concatenate.of((1_u64, Package((5_u64,)))) =>
            "Buffer([01, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00, 00])",
    }
}

#[test]
fn middle_clamps_to_its_source() {
    outcomes! {
        Operation::Middle.of(("abcdef", 1_u64, 3_u64)) => "\"bcd\"",
        Operation::Middle.of(("abcdef", 4_u64, 30_u64)) => "\"ef\"",
        Operation::Middle.of(("abcdef", 9_u64, 1_u64)) => "\"\"",
        Operation::Middle.of((Buffer(&[1, 2, 3]), 1_u64, 1_u64)) => "Buffer([02])",
        Operation::Middle.of((Buffer(&[1, 2, 3]), u64::MAX, u64::MAX)) => "Buffer([])",
        Operation::Middle.of((0x1122_u64, 0_u64, 2_u64)) => "Buffer([22, 11])",
    }
}

#[test]
fn matching_searches_packages() {
    let numbers = || {
        Package((
            1981_u64, 1983_u64, 1985_u64, 1987_u64, 1989_u64, 1990_u64, 1991_u64,
        ))
    };
    let search = |first, left: u64, second, right: u64, start: u64| {
        evaluate(give(Operation::Match.of((
            numbers(),
            first,
            left,
            second,
            right,
            start,
        ))))
    };
    assert_eq!(
        search(MatchOperator::Equal, 1985, MatchOperator::Always, 0, 0),
        "0x2"
    );
    assert_eq!(
        search(MatchOperator::Greater, 1985, MatchOperator::Less, 1990, 0),
        "0x3"
    );
    assert_eq!(
        search(
            MatchOperator::GreaterOrEqual,
            1985,
            MatchOperator::LessOrEqual,
            1985,
            0
        ),
        "0x2"
    );
    assert_eq!(
        search(MatchOperator::Less, 1981, MatchOperator::Always, 0, 0),
        TRUE
    );
    assert_eq!(
        search(MatchOperator::Always, 0, MatchOperator::Always, 0, 5),
        "0x5"
    );
    assert_eq!(
        search(MatchOperator::Always, 0, MatchOperator::Always, 0, 7),
        "IndexOutOfBounds"
    );
    assert_eq!(
        search(MatchOperator::Unknown(6), 0, MatchOperator::Always, 0, 0),
        "ValueOutOfRange"
    );
}

#[test]
fn sizes_and_types_are_measured() {
    let body = |operation: Operation, value: &'static str| {
        (
            name("NUMB", 5_u64),
            name("TEXT", "abc"),
            name("DATA", Buffer(&[1, 2, 3, 4])),
            name("PACK", Package((1_u64, "b"))),
            Operation::Mutex.of(("LOCK", 0_u8)),
            Operation::Event.of(("EVNT",)),
            give(operation.of((value,))),
        )
    };
    let size = |value| evaluate(body(Operation::SizeOf, value));
    assert_eq!(
        [size("NUMB"), size("TEXT"), size("DATA"), size("PACK")],
        ["0x8", "0x3", "0x4", "0x2"]
    );
    assert_eq!(size("LOCK"), "UnexpectedType");
    let kind = |value| evaluate(body(Operation::ObjectType, value));
    assert_eq!(
        [kind("NUMB"), kind("TEXT"), kind("DATA"), kind("PACK")],
        ["0x1", "0x2", "0x3", "0x4"]
    );
    assert_eq!(
        [kind("LOCK"), kind("EVNT"), kind("MAIN"), kind("\\_SB")],
        ["0x9", "0x7", "0x8", "0x6"]
    );
    outcomes! {
        Operation::ObjectType.of((Local(0),)) => "0x0",
        Operation::ObjectType.of((Token::Debug,)) => "0x10",
        Operation::ObjectType.of(("ABSE",)) => "UndefinedName",
    }
}

#[test]
fn resource_templates_join_without_their_end_tags() {
    outcomes! {
        Operation::ConcatenateResources.of((
            Buffer(&[0x22, 1, 0, 0x79, 0]),
            Buffer(&[0x22, 2, 0, 0x79, 0]),
        )) => "Buffer([22, 01, 00, 22, 02, 00, 79, 00])",
        Operation::ConcatenateResources.of((Buffer(&[]), Buffer(&[0x79, 0]))) => "Buffer([79, 00])",
        Operation::ConcatenateResources.of((Buffer(&[0x22, 1]), Buffer(&[0x79, 0]))) =>
            "InvalidStructure { position: 58 }",
        Operation::ConcatenateResources.of((1_u64, Buffer(&[0x79, 0]))) => "UnexpectedType",
        Operation::ConcatenateResources.of((Buffer(&[0x78]), Buffer(&[0x79, 0]))) =>
            "InvalidStructure { position: 56 }",
    }
}

#[test]
fn methods_supply_every_operand() {
    for (body, expected) in [
        ("Return (SizeOf (GIVE ()))", "0x3"),
        ("Return (SizeOf (PACK ()))", "0x2"),
        ("Return (SizeOf (FIVE ()))", "0x8"),
        ("Return (SizeOf (LINK ()))", "0x8"),
        ("Return (SizeOf (NADA ()))", "0x8"),
        ("Return (SizeOf (DerefOf (LINK ())))", "0x8"),
        ("Return (DerefOf (GIVE ()))", "UnexpectedType"),
        ("Return (DerefOf (TEXT ()))", "0x4"),
        ("Return (DerefOf (PACK () [1]))", "0x2"),
        ("Return (Match (PACK (), MEQ, 2, MTR, 0, 0))", "0x1"),
        ("Return (GIVE () [0])", "Reference(0x1)"),
        ("Increment (GIVE ())", "UnexpectedType"),
        ("Increment (LINK ()) Return (NUMB)", "0x5"),
        ("Notify (LINK (), 1)", "UnexpectedType"),
        ("Notify (GIVE (), 1)", "UnexpectedType"),
        ("Unload (FIVE ())", "UnexpectedType"),
        ("Acquire (GIVE (), 0)", "UnexpectedType"),
    ] {
        let terms = format!(
            "Name (NUMB, 4)
            Method (NADA) {{}}
            Method (FIVE) {{Return (5)}}
            Method (TEXT) {{Return (\"NUMB\")}}
            Method (LINK) {{Return (RefOf (NUMB))}}
            Method (GIVE) {{Return (Buffer () {{1, 2, 3}})}}
            Method (PACK) {{Return (Package () {{1, 2}})}}
            Method (MAIN) {{{body}}}"
        );
        let mut laboratory = Laboratory::from_source(&terms);
        assert_eq!(laboratory.call("MAIN", &[]), expected, "{body}");
    }
}

#[test]
fn coded_decimals_fit_the_width_of_their_table() {
    let convert = |value: u32| {
        let code = compile(&format!("Method (MAIN) {{Return (ToBCD ({value}))}}"));
        Laboratory::from_code(1, &code).call("MAIN", &[])
    };
    assert_eq!(convert(99_999_999), "0x99999999");
    assert_eq!(convert(100_000_000), "ValueOutOfRange");
}

#[test]
fn searching_skips_what_cannot_be_compared() {
    let terms = "Name (PACK, Package (6) {1, \"text\", 20, Package () {}, 7})";
    let run = |body| crate::run_with(terms, body);
    assert_eq!(run("Return (Match (PACK, MGT, 1, MLT, 10, 0))"), "0x4");
    assert_eq!(run("Return (Match (PACK, MEQ, 7, MTR, 0, 0))"), "0x4");
    assert_eq!(run("Return (Match (PACK, MGT, 1, MLT, 5, 0))"), TRUE);
    assert_eq!(run("Return (Match (PACK, MGT, 0, MTR, 0, 1))"), "0x2");
}

#[test]
fn searching_compares_texts_and_buffers_by_their_content() {
    let terms = "Name (PACK, Package () {
        \"plum\", \"pear\", Buffer () {7, 0}, Buffer () {7}, \"pears\"
    })";
    for (search, expected) in [
        ("MEQ, \"pear\", MTR, 0", "0x1"),
        ("MTR, 0, MEQ, \"pear\"", "0x1"),
        ("MEQ, Buffer () {7}, MTR, 0", "0x3"),
        ("MTR, 0, MEQ, Buffer () {7}", "0x3"),
        ("MGT, \"pear\", MLT, \"plum\"", "0x4"),
        ("MEQ, \"peach\", MTR, 0", TRUE),
    ] {
        let body = format!("Return (Match (PACK, {search}, 0))");
        assert_eq!(crate::run_with(terms, &body), expected, "{search}");
    }
}

const OPERATORS: &str = "
    ITEM++; ITEM--; !ITEM; ~ITEM; SizeOf (ITEM);
    FindSetLeftBit (ITEM, KEEP); FindSetRightBit (ITEM, KEEP);
    ToBCD (ITEM, KEEP); FromBCD (ITEM, KEEP); ToBuffer (ITEM, KEEP); ToInteger (ITEM, KEEP);
    ToDecimalString (ITEM, KEEP); ToHexString (ITEM, KEEP);
    ToString (ITEM, 1, KEEP); ToString (1, ITEM, KEEP);
    Add (ITEM, 1, KEEP); Add (1, ITEM, KEEP); Subtract (ITEM, 1, KEEP); Subtract (1, ITEM, KEEP);
    Multiply (ITEM, 1, KEEP); Multiply (1, ITEM, KEEP); Mod (ITEM, 1, KEEP); Mod (1, ITEM, KEEP);
    And (ITEM, 1, KEEP); And (1, ITEM, KEEP); NAnd (ITEM, 1, KEEP); NAnd (1, ITEM, KEEP);
    Or (ITEM, 1, KEEP); Or (1, ITEM, KEEP); NOr (ITEM, 1, KEEP); NOr (1, ITEM, KEEP);
    XOr (ITEM, 1, KEEP); XOr (1, ITEM, KEEP);
    ShiftLeft (ITEM, 1, KEEP); ShiftLeft (1, ITEM, KEEP);
    ShiftRight (ITEM, 1, KEEP); ShiftRight (1, ITEM, KEEP);
    Divide (ITEM, 1, KEEP, KEEP); Divide (1, ITEM, KEEP, KEEP);
    LAnd (ITEM, 1); LAnd (1, ITEM); LOr (ITEM, 1); LOr (1, ITEM);
    LEqual (ITEM, 1); LEqual (1, ITEM); LNotEqual (ITEM, 1); LNotEqual (1, ITEM);
    LGreater (ITEM, 1); LGreater (1, ITEM); LGreaterEqual (ITEM, 1); LGreaterEqual (1, ITEM);
    LLess (ITEM, 1); LLess (1, ITEM); LLessEqual (ITEM, 1); LLessEqual (1, ITEM);
    Index (ITEM, 0, KEEP); Index (\"text\", ITEM, KEEP); Index (PACK, ITEM, KEEP);
    Mid (ITEM, 1, 1, KEEP); Mid (\"text\", ITEM, 1, KEEP); Mid (\"text\", 1, ITEM, KEEP);
    Match (ITEM, MTR, 0, MTR, 0, 0); Match (PACK, MTR, ITEM, MTR, 0, 0);
    Match (PACK, MTR, 0, MTR, ITEM, 0); Match (PACK, MTR, 0, MTR, 0, ITEM);
    ConcatenateResTemplate (ITEM, Buffer () {0x79, 0}, KEEP);
    ConcatenateResTemplate (Buffer () {0x79, 0}, ITEM, KEEP);
    Fatal (1, 2, ITEM); Sleep (ITEM); Stall (ITEM); Wait (SIGN, ITEM); Unload (ITEM);
    Acquire (ITEM, 0); Release (ITEM); Signal (ITEM); Wait (ITEM, 0); Reset (ITEM);
    If (ITEM) {KEEP = 0}; While (ITEM) {KEEP = 0 Break};
    CreateField (ITEM, 0, 8, TEMP); CreateField (KEEP, ITEM, 8, TEMP);
    OperationRegion (TEMP, SystemMemory, ITEM, 1); OperationRegion (TEMP, SystemMemory, 0, ITEM);
    Local0 = Buffer (ITEM) {}; Local0 = Package (ITEM) {}; KEEP = ITEM
";

#[test]
fn objects_without_numbers_are_no_operands() {
    for (declaration, suitable) in [
        ("Device (ITEM) {}", ""),
        ("ThermalZone (ITEM) {}", ""),
        ("PowerResource (ITEM, 0, 0) {}", ""),
        ("Processor (ITEM, 0, 0, 0) {}", ""),
        ("Method (ITEM) {Return (0)}", ""),
        ("OperationRegion (ITEM, SystemMemory, 0, 1)", ""),
        ("Mutex (ITEM)", "Acquire,Release"),
        ("Event (ITEM)", "Signal,Wait (ITEM,Reset"),
        (
            "Name (ITEM, Package () {1})",
            "SizeOf,Index (ITEM,Match (ITEM",
        ),
    ] {
        for term in OPERATORS.split(';').map(str::trim) {
            if suitable
                .split_terminator(',')
                .any(|start| term.starts_with(start))
            {
                continue;
            }
            let (object, reference) =
                (term.replace("ITEM", "Local7"), term.replace("ITEM", "Arg0"));
            let mut laboratory = Laboratory::from_source(&format!(
                "{declaration} Event (SIGN) Name (KEEP, 7) Name (PACK, Package () {{1, 2}})
                Method (HOLD) {{CopyObject (DerefOf (RefOf (ITEM)), Local7) {object}}}
                Method (TAKE, 1) {{ {reference} }}
                Method (GIVE) {{TAKE (RefOf (ITEM))}}"
            ));
            let (mut machine, host) = laboratory.boot();
            for method in ["HOLD", "GIVE"] {
                let outcome = describe(machine.call(host, Node::ROOT, method, &[]));
                assert_eq!(outcome, "UnexpectedType", "{term} {declaration}");
            }
            let kept = machine.object(locate(&machine, "KEEP")).unwrap();
            assert_eq!(kept, Object::Integer(7), "{term} {declaration}");
        }
    }
}

const COMBINATIONS: &str = "
    Concatenate (ITEM, 1, KEEP); Concatenate (1, ITEM, KEEP);
    Concatenate (ITEM, \"a\", KEEP); Concatenate (\"a\", ITEM, KEEP);
    Concatenate (ITEM, Buffer () {9}, KEEP); Concatenate (Buffer () {9}, ITEM, KEEP);
    LEqual (\"5\", ITEM); LEqual (ITEM, \"5\"); LLess (\"5\", ITEM); LLess (ITEM, \"5\");
    LEqual (Buffer () {5}, ITEM); LEqual (ITEM, Buffer () {5});
    LLess (Buffer () {5}, ITEM); LLess (ITEM, Buffer () {5});
    Mid (ITEM, 0, 100, KEEP); ToString (ITEM, 100, KEEP); ToString (ITEM, Ones, KEEP);
    Match (Package () {5, \"5\", Buffer () {5}}, MEQ, ITEM, MTR, 0, 0);
    Match (Package () {\"5\", Buffer () {5}, 5}, MGT, ITEM, MTR, 0, 0);
    Match (Package () {Buffer () {5}, 5, \"5\"}, MLT, 1, MLT, ITEM, 0)
";

fn observe(preparation: &str, item: &str, values: &[Object<'_>]) -> Vec<String> {
    let supplier = [preparation, item].concat();
    let is_field = ["FLD", "SLIC"].iter().any(|name| supplier.contains(name));
    let terms = OPERATORS.split(';').chain(COMBINATIONS.split(';'));
    let terms = terms
        .map(str::trim)
        .filter(|term| !term.starts_with("KEEP"))
        .filter(|term| !(is_field && term.starts_with("SizeOf")))
        .filter(|term| !(item.ends_with("()") && term.starts_with("ITEM")));
    let methods: Vec<_> = terms
        .enumerate()
        .map(|(index, term)| {
            format!(
                "Method (T{index:03}, 4) {{{preparation} KEEP = 7 {}}}
                Method (M{index:03}, 1) {{
                    CopyObject (Arg0, NAME) CopyObject (7, KEEP) Local0 = LIST [1] = Arg0
                    Debug = \"{}\"
                    T{index:03} (Arg0, RefOf (NAME), RefOf (Local0), LIST [1])
                }}",
                term.replace("ITEM", item),
                term.replace('"', "'")
            )
        })
        .collect();
    let mut laboratory = Laboratory::from_source(&format!(
        "Name (NAME, 0) Alias (NAME, SAME) Name (HOLD, 0) Name (KEEP, 7) Event (SIGN)
        Name (LIST, Package (2) {{}}) Name (PACK, Package () {{1, 2}})
        OperationRegion (REGI, SystemMemory, 0x4000, 0x100)
        Field (REGI, AnyAcc) {{FLD0, 64, FLD1, 72}}
        Name (BUFF, Buffer (8) {{}}) CreateQWordField (BUFF, 0, FLD2)
        Method (GIVE) {{Return (DerefOf (RefOf (NAME)))}} Method (LINK) {{Return (RefOf (NAME))}}
        {}",
        methods.concat()
    ));
    let (mut machine, host) = laboratory.boot();
    let mut observations = Vec::new();
    for value in values {
        for index in 0..methods.len() {
            host.faults.clear();
            host.journal.clear();
            let name = format!("M{index:03}");
            let outcome = describe(machine.call(host, Node::ROOT, &name, &[*value]));
            let outcome = outcome.split(" {").next().unwrap();
            let kept = machine.object(locate(&machine, "KEEP"));
            let count = host.faults.len();
            let journal = host.journal.join(" ");
            observations.push(format!("{value:?} {journal}: {outcome} {kept:?} {count}"));
        }
    }
    observations
}

#[test]
fn operands_mean_the_same_however_they_are_supplied() {
    let numbers = [5, 0, 0x1234_5678_90AB_CDEF, u64::MAX].map(Object::Integer);
    let texts = ["5", "", "0x1A", "some text"].map(Object::from);
    let buffers = [
        &[5][..],
        &[1, 2, 3],
        &[0x79, 0],
        &[1, 2, 3, 4, 5, 6, 7, 8, 9],
    ];
    let buffers = buffers.map(Object::Buffer);
    let everything = [&numbers[..], &texts, &buffers, &[Object::Buffer(&[])]].concat();
    let slice = "CreateField (NAME, 0, 8 * SizeOf (NAME), SLIC)";
    let sliced = format!("{slice} Local0 = RefOf (SLIC)");
    let expected = observe("", "NAME", &everything);
    for (preparation, item, values) in [
        ("", "Arg0", &everything[..]),
        ("", "Arg1", &everything),
        ("", "Arg2", &everything),
        ("", "Arg3", &everything),
        ("Local0 = Arg0", "Local0", &everything),
        ("CopyObject (NAME, Local0)", "Local0", &everything),
        ("Local0 = RefOf (NAME)", "Local0", &everything),
        ("Local0 = RefOf (Arg0)", "Local0", &everything),
        ("Local0 = LIST [1]", "Local0", &everything),
        ("CopyObject (RefOf (NAME), HOLD)", "HOLD", &everything),
        ("", "SAME", &everything),
        ("", "LIST [1]", &everything),
        ("", "DerefOf (LIST [1])", &everything),
        ("", "DerefOf (RefOf (NAME))", &everything),
        ("", "GIVE ()", &everything),
        ("", "LINK ()", &everything),
        ("FLD0 = Arg0", "FLD0", &numbers),
        ("FLD0 = Arg0 Local0 = RefOf (FLD0)", "Local0", &numbers),
        ("FLD1 = Arg0", "FLD1", &buffers[3..]),
        ("FLD2 = Arg0", "FLD2", &numbers),
        (slice, "SLIC", &buffers),
        (&sliced, "Local0", &buffers),
    ] {
        let mut expected = expected.iter();
        for observation in observe(preparation, item, values) {
            let (start, _) = observation.split_once(": ").unwrap();
            let expected = expected.find(|expected| expected.starts_with(start));
            assert_eq!(Some(&observation), expected, "{preparation} {item}");
        }
    }
}

#[test]
fn numbers_have_no_elements() {
    assert_eq!(crate::run("Return (Index (Local0, 0))"), "UnexpectedType");
    assert_eq!(
        crate::run("Local0 = 5 Return (Index (Local0, 0))"),
        "UnexpectedType"
    );
}

#[test]
fn walking_through_descriptors_costs_their_bytes() {
    let terms = "External (ONE0) External (TWO0)
        ConcatenateResTemplate (ONE0, TWO0, Local0) Name (LAST, 0)";
    let table = seal(*b"SSDT", 2, &compile(terms));
    let join = |first: &[u8], second: &[u8]| {
        crate::price_of("", |machine, host| {
            for (name, content) in [("ONE0", first), ("TWO0", second)] {
                let content = Object::Buffer(content);
                machine.define(Node::ROOT, name, &content).unwrap();
            }
            let _ = machine.load(host, &table);
        })
    };
    let (empty, damaged) = ([0x79, 0], [0x30; 0x1000]);
    let mut sound = damaged;
    sound[0xFFE] = 0x79;
    let cheapest = join(&empty, &empty);
    for (first, second, copied) in [
        (&sound[..], &empty[..], 0x200),
        (&empty, &sound, 0x200),
        (&damaged, &empty, 0),
        (&empty, &damaged, 0),
    ] {
        let excess = join(first, second) - cheapest;
        let expected = 0x1000 + copied;
        assert!(
            (expected - 16..expected + 16).contains(&excess),
            "{excess:#X}"
        );
    }
}

#[test]
fn searching_costs_every_element() {
    let search = |size| {
        crate::price(&format!(
            "Name (PACK, Package ({size}) {{}}) Method (MAIN) {{Match (PACK, MEQ, 1, MTR, 0, 0)}}"
        ))
    };
    assert!(search(250) > search(50) + 190);
}
