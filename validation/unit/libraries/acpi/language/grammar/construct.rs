// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests every word of the source language: its meaning, its case and its printed form.

use acpi::bytecode::decoder::{Decoder, Event};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::foundation::reader::Reader;
use acpi::language::document::program::Program;

use crate::{block, compile, path, problems, translations, write};

const TERMS: [(Operation, &str); 92] = [
    (Operation::Acquire, "Acquire (ABCD, 0xFFFF)"),
    (Operation::Add, "Add (Local0, Arg0, Local1)"),
    (Operation::Alias, "Alias (ABCD, EFGH)"),
    (Operation::And, "And (Local0, Arg0, Local1)"),
    (
        Operation::BankField,
        "BankField (ABCD, EFGH, 1, ByteAcc, Lock, WriteAsOnes) {\n        IJKL, 8\n    }",
    ),
    (Operation::Break, "Break"),
    (Operation::BreakPoint, "BreakPoint"),
    (Operation::Buffer, "Buffer (Local0) {}"),
    (Operation::Concatenate, "Concatenate (Local0, Arg0, Local1)"),
    (
        Operation::ConcatenateResources,
        "ConcatenateResTemplate (Local0, Arg0, Local1)",
    ),
    (
        Operation::ConditionalReferenceOf,
        "CondRefOf (ABCD, Local1)",
    ),
    (Operation::Continue, "Continue"),
    (Operation::CopyObject, "CopyObject (Local0, ABCD)"),
    (Operation::CreateBitField, "CreateBitField (ABCD, 1, EFGH)"),
    (
        Operation::CreateByteField,
        "CreateByteField (ABCD, 1, EFGH)",
    ),
    (
        Operation::CreateDoubleWordField,
        "CreateDWordField (ABCD, 1, EFGH)",
    ),
    (Operation::CreateField, "CreateField (ABCD, 1, 2, EFGH)"),
    (
        Operation::CreateQuadWordField,
        "CreateQWordField (ABCD, 1, EFGH)",
    ),
    (
        Operation::CreateWordField,
        "CreateWordField (ABCD, 1, EFGH)",
    ),
    (
        Operation::DataTableRegion,
        "DataTableRegion (ABCD, \"OEM1\", \"\", \"\")",
    ),
    (Operation::Decrement, "Decrement (Local0)"),
    (Operation::Dereference, "DerefOf (Local0)"),
    (Operation::Device, "Device (ABCD) {}"),
    (Operation::Divide, "Divide (Local0, Arg0, Local1, Local2)"),
    (Operation::Else, "If (Local0) {} Else {}"),
    (Operation::Event, "Event (ABCD)"),
    (
        Operation::External,
        "External (ABCD, MethodObj, , {UnknownObj, UnknownObj})",
    ),
    (Operation::Fatal, "Fatal (1, 2, Local0)"),
    (
        Operation::Field,
        "Field (ABCD, AnyAcc, NoLock, Preserve) {\n        EFGH, 8\n    }",
    ),
    (Operation::FindSetLeftBit, "FindSetLeftBit (Local0, Local1)"),
    (
        Operation::FindSetRightBit,
        "FindSetRightBit (Local0, Local1)",
    ),
    (
        Operation::FromBinaryCodedDecimal,
        "FromBCD (Local0, Local1)",
    ),
    (Operation::If, "If (Local0) {}"),
    (Operation::Increment, "Increment (Local0)"),
    (Operation::Index, "Index (Local0, 1, Local1)"),
    (
        Operation::IndexField,
        "IndexField (ABCD, EFGH, ByteAcc, NoLock, WriteAsZeros) {\n        IJKL, 8\n    }",
    ),
    (Operation::LogicalAnd, "LAnd (Local0, Arg0)"),
    (Operation::LogicalEqual, "LEqual (Local0, Arg0)"),
    (Operation::LogicalGreater, "LGreater (Local0, Arg0)"),
    (Operation::LogicalLess, "LLess (Local0, Arg0)"),
    (Operation::LogicalNot, "LNot (Local0)"),
    (Operation::Load, "Load (ABCD, Local0)"),
    (
        Operation::LoadTable,
        "LoadTable (\"OEM1\", \"\", \"\", \"\", \"\", 0)",
    ),
    (Operation::LogicalOr, "LOr (Local0, Arg0)"),
    (Operation::Match, "Match (ABCD, MEQ, 1, MTR, 0, 0)"),
    (Operation::Method, "Method (ABCD, 7, Serialized, 0x0F) {}"),
    (Operation::Middle, "Mid (Local0, 1, 2, Local1)"),
    (Operation::Modulo, "Mod (Local0, Arg0, Local1)"),
    (Operation::Multiply, "Multiply (Local0, Arg0, Local1)"),
    (Operation::Mutex, "Mutex (ABCD, 1)"),
    (Operation::Name, "Name (ABCD, 1)"),
    (Operation::NotAnd, "NAnd (Local0, Arg0, Local1)"),
    (Operation::NoOperation, "Noop"),
    (Operation::NotOr, "NOr (Local0, Arg0, Local1)"),
    (Operation::Not, "Not (Local0, Local1)"),
    (Operation::Notify, "Notify (ABCD, 0x80)"),
    (Operation::ObjectType, "ObjectType (ABCD)"),
    (
        Operation::OperationRegion,
        "OperationRegion (ABCD, SystemMemory, 0, 1)",
    ),
    (Operation::Or, "Or (Local0, Arg0, Local1)"),
    (Operation::Package, "Package (4) {1}"),
    (Operation::VariablePackage, "Package (Local0) {1}"),
    (Operation::PowerResource, "PowerResource (ABCD, 1, 2) {}"),
    (Operation::Processor, "Processor (ABCD, 1, 0x0810, 6) {}"),
    (Operation::ReferenceOf, "RefOf (ABCD)"),
    (Operation::Release, "Release (ABCD)"),
    (Operation::Reset, "Reset (ABCD)"),
    (Operation::Return, "Return (Local0)"),
    (Operation::Scope, "Scope (ABCD) {}"),
    (Operation::ShiftLeft, "ShiftLeft (Local0, Arg0, Local1)"),
    (Operation::ShiftRight, "ShiftRight (Local0, Arg0, Local1)"),
    (Operation::Signal, "Signal (ABCD)"),
    (Operation::SizeOf, "SizeOf (ABCD)"),
    (Operation::Sleep, "Sleep (0x64)"),
    (Operation::Stall, "Stall (0x64)"),
    (Operation::Store, "Store (Local0, Local1)"),
    (Operation::Subtract, "Subtract (Local0, Arg0, Local1)"),
    (Operation::ThermalZone, "ThermalZone (ABCD) {}"),
    (Operation::Timer, "Timer"),
    (Operation::ToBinaryCodedDecimal, "ToBCD (Local0, Local1)"),
    (Operation::ToBuffer, "ToBuffer (Local0, Local1)"),
    (
        Operation::ToDecimalString,
        "ToDecimalString (Local0, Local1)",
    ),
    (
        Operation::ToHexadecimalString,
        "ToHexString (Local0, Local1)",
    ),
    (Operation::ToInteger, "ToInteger (Local0, Local1)"),
    (Operation::ToString, "ToString (Local0, 4, Local1)"),
    (Operation::Unload, "Unload (Local0)"),
    (Operation::Wait, "Wait (ABCD, 0xFFFF)"),
    (Operation::While, "While (Local0) {}"),
    (Operation::ExclusiveOr, "XOr (Local0, Arg0, Local1)"),
    (Operation::Store, "Store (Revision, Debug)"),
    (Operation::LogicalNot, "LNot (LNot (Local7))"),
    (Operation::LogicalNot, "LNotEqual (Arg6, 1)"),
    (Operation::Return, "Return (Ones)"),
];

fn recase(text: &str, change: fn(&str) -> String) -> String {
    let pieces = text.split('"').enumerate().map(|(index, piece)| {
        if index % 2 == 0 {
            change(piece)
        } else {
            String::from(piece)
        }
    });
    pieces.collect::<Vec<String>>().join("\"")
}

fn operations(code: &[u8]) -> Vec<Operation> {
    let mut frames = [0; 1024];
    let mut decoder = Decoder::new(&Reader::new(code), &mut frames);
    let mut operations = Vec::new();
    while let Some(event) = decoder.next(&()).unwrap() {
        if let Event::Begin(operation) = event {
            operations.push(operation);
        }
    }
    operations
}

#[test]
fn every_operation_has_a_word() {
    let mut memory = [0; 4096];
    for (operation, text) in TERMS {
        let source = block(text);
        let program = Program::parse(&source, &(), &mut memory).expect(text);
        let table = write(&program);
        assert!(operations(&table[36..]).contains(&operation), "{text}");
        let printed = format!("{program:#}")
            .split_whitespace()
            .collect::<String>();
        let expected: String = text.split_whitespace().collect();
        assert!(printed.contains(&expected), "{text}: {program:#}");
        for change in [str::to_uppercase, str::to_lowercase] {
            let source = block(&recase(text, change));
            let program = Program::parse(&source, &(), &mut memory).expect(text);
            assert_eq!(write(&program)[36..], table[36..], "{text}");
        }
    }
    for operation in Operation::ALL {
        let is_known = TERMS.iter().any(|(known, _)| *known == *operation);
        assert!(is_known, "{operation:?}");
    }
}

#[test]
fn every_macro_has_a_meaning() {
    for (word, meaning) in [
        (
            "If (Zero) {} ElseIf (One) {}",
            "If (0) {} Else { If (1) {} }",
        ),
        ("Local0 = Zero", "Store (0, Local0)"),
        ("Local0 = One", "Store (1, Local0)"),
        ("Local0 = Ones", "Store (0xFFFFFFFFFFFFFFFF, Local0)"),
        (
            "Return (LNotEqual (Arg0, 5))",
            "Return (LNot (LEqual (Arg0, 5)))",
        ),
        (
            "Return (LLessEqual (Arg0, 5))",
            "Return (LNot (LGreater (Arg0, 5)))",
        ),
        (
            "Return (LGreaterEqual (Arg0, 5))",
            "Return (LNot (LLess (Arg0, 5)))",
        ),
        ("Function (ABCD) {}", "Method (ABCD) {}"),
        ("Function (ABCD, , IntObj) {}", "Method (ABCD, 1) {}"),
        ("Method (ABCD, , , , , {}) {}", "Method (ABCD) {}"),
        ("Method (ABCD, , , , , IntObj) {}", "Method (ABCD, 1) {}"),
        (
            "Method (ABCD , , Serialized, 3, IntObj, {IntObj, {StrObj, BuffObj}}) {}",
            "Method (ABCD, 2, Serialized, 3) {}",
        ),
        (
            "Method (ABCD, 1 + 1, , , , {IntObj, StrObj}) {}",
            "Method (ABCD, 2) {}",
        ),
        ("Return (EisaId (\"PNP0C0A\"))", "Return (0x0A0CD041)"),
        (
            "Return (Unicode (\"A\"))",
            "Return (Buffer () {0x41, 0, 0, 0})",
        ),
        (
            "Return (RawDataBuffer (3) {1, 2, 3})",
            "Return (Buffer (3) {1, 2, 3})",
        ),
        ("Return (RawDataBuffer () {1})", "Return (Buffer () {1})"),
        (
            "Return (ResourceTemplate () {})",
            "Return (Buffer () {0x79, 0})",
        ),
        (
            "Printf (\"%o\", Arg0)",
            "Store (Concatenate (\"\", Arg0), Debug)",
        ),
        ("Fprintf (Local0, \"a\")", "Store (\"a\", Local0)"),
        ("For (, Arg0, ) { Break }", "While (Arg0) { Break }"),
        (
            "Switch (Arg0) {Case (1) {Local0 = 2} Default {Local0 = 3}}",
            "If (LEqual (Arg0, 1)) {Local0 = 2} Else {Local0 = 3}",
        ),
        (
            "Return (ToPLD (PLD_Revision = 1))",
            "Return (Buffer () {1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0})",
        ),
        (
            "Return (ToUUID (\"00010203-0405-0607-0809-0a0b0c0d0e0f\"))",
            "Return (Buffer () {3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15})",
        ),
    ] {
        assert_eq!(compile(word), compile(meaning), "{word}");
        for change in [str::to_uppercase, str::to_lowercase] {
            assert_eq!(compile(&recase(word, change)), compile(meaning), "{word}");
        }
    }
}

#[test]
fn flags_share_their_byte() {
    let comparison = (
        path("ABCD"),
        1_u8,
        Token::Local(0),
        5_u8,
        Token::Local(1),
        2_u8,
    );
    translations! {
        "Method (ABCD) {}" => Operation::Method.of((path("ABCD"), 0_u8, ())),
        "Method (ABCD, 7) {}" => Operation::Method.of((path("ABCD"), 0x07_u8, ())),
        "Method (ABCD, 1) {}" => Operation::Method.of((path("ABCD"), 0x01_u8, ())),
        "Method (ABCD, , Serialized) {}" => Operation::Method.of((path("ABCD"), 0x08_u8, ())),
        "Method (ABCD, , , 1) {}" => Operation::Method.of((path("ABCD"), 0x10_u8, ())),
        "Method (ABCD, , , 15) {}" => Operation::Method.of((path("ABCD"), 0xF0_u8, ())),
        "Mutex (ABCD)" => Operation::Mutex.of((path("ABCD"), 0_u8)),
        "Mutex (ABCD, 1)" => Operation::Mutex.of((path("ABCD"), 1_u8)),
        "Mutex (ABCD, 15)" => Operation::Mutex.of((path("ABCD"), 15_u8)),
        "Field (ABCD) {}" => Operation::Field.of((path("ABCD"), 0_u8, ())),
        "Field (ABCD, ByteAcc) {}" => Operation::Field.of((path("ABCD"), 0x01_u8, ())),
        "Field (ABCD, QWordAcc) {}" => Operation::Field.of((path("ABCD"), 0x04_u8, ())),
        "Field (ABCD, , Lock) {}" => Operation::Field.of((path("ABCD"), 0x10_u8, ())),
        "Field (ABCD, , , WriteAsOnes) {}" => Operation::Field.of((path("ABCD"), 0x20_u8, ())),
        "Field (ABCD, , , WriteAsZeros) {}" => Operation::Field.of((path("ABCD"), 0x40_u8, ())),
        "IndexField (ABCD, EFGH) {}" => {
            Operation::IndexField.of((path("ABCD"), path("EFGH"), 0_u8, ()))
        },
        "IndexField (ABCD, EFGH, ByteAcc, Lock, WriteAsZeros) {}" => {
            Operation::IndexField.of((path("ABCD"), path("EFGH"), 0x51_u8, ()))
        },
        "BankField (ABCD, EFGH, 1) {}" => {
            Operation::BankField.of((path("ABCD"), path("EFGH"), 1_u8, 0_u8, ()))
        },
        "BankField (ABCD, EFGH, 1, ByteAcc, Lock, WriteAsOnes) {}" => {
            Operation::BankField.of((path("ABCD"), path("EFGH"), 1_u8, 0x31_u8, ()))
        },
        "Processor (ABCD, 1) {}" => {
            Operation::Processor.of((path("ABCD"), 1_u8, 0_u32, 0_u8, ()))
        },
        "Processor (ABCD, 0xFF, 0xFFFFFFFF, 0xFF) {}" => {
            Operation::Processor.of((path("ABCD"), u8::MAX, u32::MAX, u8::MAX, ()))
        },
        "PowerResource (ABCD, 0xFF, 0xFFFF) {}" => {
            Operation::PowerResource.of((path("ABCD"), u8::MAX, u16::MAX, ()))
        },
        "PowerResource (ABCD, 1, 1) {}" => {
            Operation::PowerResource.of((path("ABCD"), 1_u8, 1_u16, ()))
        },
        "Fatal (0xFF, 0xFFFFFFFF, 1)" => Operation::Fatal.of((u8::MAX, u32::MAX, 1_u8)),
        "Fatal (1, 1, 1)" => Operation::Fatal.of((1_u8, 1_u32, 1_u8)),
        "OperationRegion (ABCD, 0xFF, 1, 2)" => {
            Operation::OperationRegion.of((path("ABCD"), u8::MAX, 1_u8, 2_u8))
        },
        "Return" => Operation::Return.of((0_u8,)),
        "Return ()" => Operation::Return.of((0_u8,)),
        "Return (Match (ABCD, MEQ, Local0, MGT, Local1, 2))" => {
            Operation::Return.of((Operation::Match.of(comparison),))
        },
        "Return (ToString (Local0))" => {
            Operation::Return.of((Operation::ToString.of((Token::Local(0), u64::MAX, ())),))
        },
        "Return (LoadTable (\"OEM1\", \"\", \"\"))" => {
            Operation::Return.of((Operation::LoadTable.of(("OEM1", "", "", "", "", 0_u8)),))
        },
        "External (ABCD)" => Operation::If.of((
            0_u8,
            Operation::External.of((path("ABCD"), 0_u8, 0_u8)),
        )),
    }
    problems! {
        "Method (ABCD, 8) {}" => ValueOutOfRange,
        "Method (ABCD, 0, , 16) {}" => ValueOutOfRange,
        "Mutex (ABCD, 16)" => ValueOutOfRange,
        "Field (ABCD, 16) {}" => ValueOutOfRange,
        "Field (ABCD, , 2) {}" => ValueOutOfRange,
        "Field (ABCD, , , 4) {}" => ValueOutOfRange,
        "External (ABCD, 256)" => ValueOutOfRange,
        "OperationRegion (ABCD, 256, 1, 2)" => ValueOutOfRange,
        "Return (Match (ABCD, 256, 1, 1, 1, 1))" => ValueOutOfRange,
    }
}

const LEVELS: [&[&str]; 10] = [
    &["||"],
    &["&&"],
    &["|"],
    &["^"],
    &["&"],
    &["==", "!="],
    &["<", ">", "<=", ">="],
    &["<<", ">>"],
    &["+", "-"],
    &["*", "/", "%"],
];

#[test]
fn operators_bind_by_their_level() {
    let operators: Vec<_> = (0..)
        .zip(LEVELS)
        .flat_map(|(level, symbols)| symbols.iter().map(move |symbol| (level, *symbol)))
        .collect();
    let compute = |expression: &str| compile(&format!("Return ({expression})"));
    for (outer, left) in &operators {
        for (inner, right) in &operators {
            let plain = compute(&format!("Arg0 {left} Arg1 {right} Arg2"));
            let expected = if inner > outer {
                compute(&format!("Arg0 {left} (Arg1 {right} Arg2)"))
            } else {
                compute(&format!("(Arg0 {left} Arg1) {right} Arg2"))
            };
            assert_eq!(plain, expected, "{left} {right}");
        }
        for prefix in ["~", "!"] {
            let plain = compute(&format!("{prefix}Arg0 {left} {prefix}Arg1--"));
            let expected = compute(&format!("({prefix}Arg0) {left} ({prefix}(Arg1--))"));
            assert_eq!(plain, expected, "{prefix} {left}");
        }
        let plain = compile(&format!("Local0 = Local1 += Arg0 {left} Arg1"));
        let expected = compile(&format!("Local0 = (Local1 += (Arg0 {left} Arg1))"));
        assert_eq!(plain, expected, "{left}");
    }
}

#[test]
fn similar_words_are_names() {
    for word in [
        "ABS", "AD", "ADDS", "OR2", "Z", "ZER", "ARG7", "ARG", "LCL0", "TO", "_ADD",
    ] {
        let code = compile(&format!("Return ({word})"));
        assert_eq!(operations(&code), [Operation::Return]);
        assert_eq!(code.len(), 5, "{word}");
        assert_eq!(code[1..], *format!("{word:_<4}").as_bytes());
    }
}

#[test]
fn numbers_must_fit_their_place() {
    problems! {
        "PowerResource (PWR0, 256, 0) {}" => ValueOutOfRange,
        "PowerResource (PWR0, 0, 65536) {}" => ValueOutOfRange,
        "Processor (CPU0, 256, 0, 0) {}" => ValueOutOfRange,
        "Processor (CPU0, 0, 0x100000000, 0) {}" => ValueOutOfRange,
        "Processor (CPU0, 0, 0, 256) {}" => ValueOutOfRange,
        "Fatal (256, 0, 0)" => ValueOutOfRange,
        "Fatal (0, 0x100000000, 0)" => ValueOutOfRange,
    }
}
