// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that every construct is translated into exactly the machine code it stands for.

use acpi::bytecode::assembly::{Buffer, Invocation, Package};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::language::document::diagnostic::Problem;
use acpi::language::document::program::Program;

use crate::{
    block, compile, method, name, path, problems, store, translate, translations, used_memory,
};

const IDENTIFIER: [u8; 16] = [
    0x33, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF,
];

const LOCAL: [Token<'static>; 3] = [Token::Local(0), Token::Local(1), Token::Local(2)];

#[test]
fn operators_become_operations() {
    let [a, b, c] = LOCAL;
    translations! {
        "Local0 = Local1" => Operation::Store.of((b, a)),
        "Local0 = Local1 + Local2" => Operation::Add.of((b, c, a)),
        "Local0 = (Local1 + Local2)" => Operation::Store.of((Operation::Add.of((b, c, ())), a)),
        "Local0 += Local1" => Operation::Add.of((a, b, a)),
        "Local0 -= Local1" => Operation::Subtract.of((a, b, a)),
        "Local0 *= Local1" => Operation::Multiply.of((a, b, a)),
        "Local0 /= Local1" => Operation::Divide.of((a, b, (), a)),
        "Local0 %= Local1" => Operation::Modulo.of((a, b, a)),
        "Local0 <<= Local1" => Operation::ShiftLeft.of((a, b, a)),
        "Local0 >>= Local1" => Operation::ShiftRight.of((a, b, a)),
        "Local0 &= Local1" => Operation::And.of((a, b, a)),
        "Local0 |= Local1" => Operation::Or.of((a, b, a)),
        "Local0 ^= Local1" => Operation::ExclusiveOr.of((a, b, a)),
        "Local0 = Local1 / Local2" => Operation::Divide.of((b, c, (), a)),
        "Local0 = ~Local1" => Operation::Not.of((b, a)),
        "Local0 = !Local1" => Operation::Store.of((Operation::LogicalNot.of((b,)), a)),
        "Local0 = Local1 [Local2]" => Operation::Index.of((b, c, a)),
        "Local0++" => Operation::Increment.of((a,)),
        "Local0--" => Operation::Decrement.of((a,)),
        "Local0 = Local1 = Local2" => {
            Operation::Store.of((Operation::Store.of((c, b)), a))
        },
        "Local0 = Local1 != Local2" => {
            let equality = Operation::LogicalEqual.of((b, c));
            Operation::Store.of((Operation::LogicalNot.of((equality,)), a))
        },
        "Local0 = Local1 <= Local2" => {
            let greater = Operation::LogicalGreater.of((b, c));
            Operation::Store.of((Operation::LogicalNot.of((greater,)), a))
        },
        "Local0 = LGreaterEqual (Local1, Local2)" => {
            let less = Operation::LogicalLess.of((b, c));
            Operation::Store.of((Operation::LogicalNot.of((less,)), a))
        },
    }
}

#[test]
fn precedence_follows_the_language_c() {
    let [a, b, c] = LOCAL;
    let product = Operation::Multiply.of((b, c, ()));
    let sum = Operation::Add.of((a, b, ()));
    translations! {
        "Return (Local0 + Local1 * Local2)" => {
            Operation::Return.of((Operation::Add.of((a, product, ())),))
        },
        "Return ((Local0 + Local1) * Local2)" => {
            Operation::Return.of((Operation::Multiply.of((sum, c, ())),))
        },
        "Return (Local0 + Local1 + Local2)" => {
            Operation::Return.of((Operation::Add.of((sum, c, ())),))
        },
        "Return (Local0 << 1 + 2 & 3 == 4 | 5 ^ 6 && 7 || 8)" => {
            let shift = Operation::ShiftLeft.of((a, Operation::Add.of((1_u8, 2_u8, ())), ()));
            let equality = Operation::LogicalEqual.of((3_u8, 4_u8));
            let and = Operation::And.of((shift, equality, ()));
            let exclusive = Operation::ExclusiveOr.of((5_u8, 6_u8, ()));
            let or = Operation::Or.of((and, exclusive, ()));
            let both = Operation::LogicalAnd.of((or, 7_u8));
            Operation::Return.of((Operation::LogicalOr.of((both, 8_u8)),))
        },
        "Return (~Local0++ [1])" => {
            let increment = Operation::Increment.of((a,));
            let index = Operation::Index.of((increment, 1_u8, ()));
            Operation::Return.of((Operation::Not.of((index, ())),))
        },
        "Return (!!Local0)" => {
            let negation = Operation::LogicalNot.of((a,));
            Operation::Return.of((Operation::LogicalNot.of((negation,)),))
        },
    }
}

#[test]
fn assignments_take_the_nearest_place() {
    let [a, b, c] = LOCAL;
    let sum = Operation::Add.of((b, c, ()));
    let store = Operation::Store.of((c, b));
    let total = Operation::Add.of((a, store, ()));
    translations! {
        "Return (Local0 + Local1 = Local2)" => Operation::Return.of((total,)),
        "Local3 = Local0 + Local1 = Local2" => {
            Operation::Add.of((a, store, Token::Local(3)))
        },
        "Return (Local0 * Local1 = Local2 + Local1)" => {
            let sum = Operation::Add.of((c, b, b));
            Operation::Return.of((Operation::Multiply.of((a, sum, ())),))
        },
        "Return (Local0 == Local1 += Local2)" => {
            let sum = Operation::Add.of((b, c, b));
            Operation::Return.of((Operation::LogicalEqual.of((a, sum)),))
        },
        "Return (!Local1 = Local2)" => {
            Operation::Return.of((Operation::LogicalNot.of((store,)),))
        },
        "Return (~Local0 + Local1 = Local2)" => {
            let complement = Operation::Not.of((a, ()));
            Operation::Return.of((Operation::Add.of((complement, store, ())),))
        },
        "Return (Local0 - Local1 [2] = Local2)" => {
            let index = Operation::Index.of((b, 2_u8, ()));
            let store = Operation::Store.of((c, index));
            Operation::Return.of((Operation::Subtract.of((a, store, ())),))
        },
        "Return (Local0 && DerefOf (Local1) = Local2)" => {
            let content = Operation::Dereference.of((b,));
            let store = Operation::Store.of((c, content));
            Operation::Return.of((Operation::LogicalAnd.of((a, store)),))
        },
        "Return (Local0 | Debug = Local1 = Local2)" => {
            let store = Operation::Store.of((store, Token::Debug));
            Operation::Return.of((Operation::Or.of((a, store, ())),))
        },
        "Return (Local0 + (Local1 = Local2) + Local1)" => {
            Operation::Return.of((Operation::Add.of((total, b, ())),))
        },
        "Return (Local0 + (Local1 + Local2))" => {
            Operation::Return.of((Operation::Add.of((a, sum, ())),))
        },
    }
    problems! {
        "Local0 = Local1 + 1 = Local2" => MisplacedTerm,
        "Local0 = Local1 + Local1++ = Local2" => MisplacedTerm,
        "Local0 + 1 = Local2" => MisplacedTerm,
    }
}

#[test]
fn chains_of_assignments_nest_whatever_they_hold() {
    for (chain, nested) in [
        ("Local0 = 5 = Local1", "Store (Store (Local1, 5), Local0)"),
        ("5 = 5 = 5", "Store (Store (5, 5), 5)"),
        ("Local0 += 5 = Local1", "Local0 += (5 = Local1)"),
        (
            "Local0 = 5 += Local1 = 2",
            "Store (Add (5, Store (2, Local1), 5), Local0)",
        ),
    ] {
        assert_eq!(compile(chain), compile(nested), "{chain}");
    }
}

#[test]
fn omitted_arguments_take_their_defaults() {
    let [a, b, c] = LOCAL;
    translations! {
        "Add (Local0, Local1)" => Operation::Add.of((a, b, ())),
        "Add (Local0, Local1, )" => Operation::Add.of((a, b, ())),
        "Divide (Local0, Local1, , Local2)" => Operation::Divide.of((a, b, (), c)),
        "Return" => Operation::Return.of((0_u8,)),
        "Return ()" => Operation::Return.of((0_u8,)),
        "ToString (Local0)" => Operation::ToString.of((a, u64::MAX, ())),
        "ToString (Local0, 4, Local1)" => Operation::ToString.of((a, 4_u8, b)),
        "Mutex (MTX0)" => Operation::Mutex.of((path("MTX0"), 0_u8)),
        "Mutex (MTX0, 15)" => Operation::Mutex.of((path("MTX0"), 15_u8)),
        "Method (MTH0) {}" => Operation::Method.of((path("MTH0"), 0_u8, ())),
        "Method (MTH0, 3, Serialized, 2, IntObj, {IntObj, {StrObj, BuffObj}, PkgObj}) {}" => {
            Operation::Method.of((path("MTH0"), 0x2B_u8, ()))
        },
        "Function (MTH0, IntObj, {IntObj, StrObj}) {}" => {
            Operation::Method.of((path("MTH0"), 2_u8, ()))
        },
        "Processor (CPU0, 1) {}" => {
            Operation::Processor.of((path("CPU0"), 1_u8, 0_u32, 0_u8, ()))
        },
        "LoadTable (\"OEM1\", \"MYOEM\", \"TABLE1\")" => {
            Operation::LoadTable.of(("OEM1", "MYOEM", "TABLE1", "", "", 0_u8))
        },
        "Timer" => Operation::Timer.of(()),
        "Timer ()" => Operation::Timer.of(()),
        "Noop; BreakPoint;;" => (Operation::NoOperation.of(()), Operation::BreakPoint.of(())),
        "CondRefOf (ABCD)" => Operation::ConditionalReferenceOf.of((path("ABCD"), ())),
        "Acquire (ABCD, Ones)" => Operation::Acquire.of((path("ABCD"), 0xFFFF_u16)),
        "Method (MTH0, Ones) {}" => method("MTH0", 7, ()),
    }
}

#[test]
fn data_is_counted_and_folded() {
    translations! {
        "Name (DATA, Buffer () {1, 2, 3})" => Operation::Name.of((path("DATA"), Buffer(&[1, 2, 3]))),
        "Name (DATA, Buffer {1, 2, 3, })" => Operation::Name.of((path("DATA"), Buffer(&[1, 2, 3]))),
        "Name (DATA, Buffer (2 + 3) {1 << 4, Ones, 0x7F})" => {
            Operation::Name.of((path("DATA"), Operation::Buffer.of((5_u8, &[0x10_u8, 0xFF, 0x7F][..]))))
        },
        "Name (DATA, Buffer () {\"AB\"})" => {
            Operation::Name.of((path("DATA"), Buffer(b"AB\0")))
        },
        "Name (DATA, Package () {1, \"two\", Buffer () {3}, \\_SB, Package () {4}})" => {
            let elements = (1_u8, "two", Buffer(&[3]), path("\\_SB"), Package((4_u8,)));
            Operation::Name.of((path("DATA"), Package(elements)))
        },
        "Name (DATA, Package (4) {1})" => {
            Operation::Name.of((path("DATA"), Operation::Package.of((4_u8, 1_u8))))
        },
        "Return (Package (Local0) {1})" => {
            Operation::Return.of((Operation::VariablePackage.of((Token::Local(0), 1_u8)),))
        },
        "Name (DATA, Package (0x200) {})" => {
            Operation::Name.of((path("DATA"), Operation::VariablePackage.of((0x200_u16, ()))))
        },
        "Name (DATA, (1 + 2) * 3)" => Operation::Name.of((path("DATA"), 9_u8)),
        "Name (DATA, EisaId (\"PNP0A03\"))" => {
            Operation::Name.of((path("DATA"), 0x030A_D041_u32))
        },
        "Name (DATA, ToUUID (\"00112233-4455-6677-8899-AABBCCDDEEFF\"))" => {
            Operation::Name.of((path("DATA"), Buffer(&IDENTIFIER)))
        },
        "Name (DATA, Unicode (\"Hi\"))" => {
            Operation::Name.of((path("DATA"), Buffer(&[b'H', 0, b'i', 0, 0, 0])))
        },
    }
}

#[test]
fn names_and_calls_are_told_apart() {
    let [a, ..] = LOCAL;
    let call = Invocation {
        method: path("MTH0"),
        arguments: (a, 2_u8),
    };
    let nested = Invocation {
        method: path("\\_SB.MTH0"),
        arguments: (call, 3_u8),
    };
    translations! {
        "MTH0 (Local0, 2)" => call,
        "\\_SB.MTH0 (MTH0 (Local0, 2), 3)" => nested,
        "Return (^MTH0)" => Operation::Return.of((path("^MTH0"),)),
        "Return (^^PCI0.MTH0)" => Operation::Return.of((path("^^PCI0.MTH0"),)),
        "Return (Local0^ABCD)" => {
            Operation::Return.of((Operation::ExclusiveOr.of((a, path("ABCD"), ())),))
        },
        "Return (.Zero)" => Operation::Return.of((path("ZERO"),)),
        "Name (.Zero, 1)" => Operation::Name.of((path("ZERO"), 1_u8)),
        "Name (ONE_, 1)" => Operation::Name.of((path("ONE"), 1_u8)),
        "Name (NAME, 1)" => Operation::Name.of((path("NAME"), 1_u8)),
        "Return (Name)" => Operation::Return.of((path("NAME"),)),
        "Name (NOT, 1) Local0 = NOT" => (name("NOT", 1_u8), store(path("NOT"), a)),
        "Method (IO, 2) {} IO (1, 2)" => {
            let call = Invocation {
                method: path("IO"),
                arguments: (1_u8, 2_u8),
            };
            (method("IO", 2, ()), call)
        },
    }
}

#[test]
fn mistakes_are_named_where_they_happen() {
    problems! {
        "Name (DATA)" => TooFewArguments,
        "Name (DATA, 1, 2)" => TooManyArguments,
        "Store (Local0, Local1,)" => TooManyArguments,
        "Name (DATA, 1" => Expected(")"),
        "Name (1, 1)" => Expected("a name"),
        "Name (TOOLONG, 1)" => InvalidName,
        "Name (Zero, 1)" => InvalidName,
        "Name (Debug, 1)" => InvalidName,
        "Load (Arg0, Local0)" => InvalidName,
        "Load (Local1, Local0)" => InvalidName,
        "Alias (ABCD, One)" => InvalidName,
        "External (ABCD, MethodObj, 5)" => Expected("an object type"),
        "External (ABCD, MethodObj, {IntObj, {StrObj, 5}})" => Expected("an object type"),
        "External (ABCD, MethodObj, Nonsense)" => Expected("an object type"),
        "Function (ABCD, , {5}) {}" => Expected("an object type"),
        "Method (ABCD, 0, , , , IntObj) {}" => WrongArgumentCount,
        "Method (ABCD, 1, , , , {}) {}" => WrongArgumentCount,
        "Method (ABCD, 2, , , , {IntObj, StrObj, IntObj}) {}" => WrongArgumentCount,
        "Local0 = " => Expected("a term"),
        "Local0 = LNotEqual" => InvalidName,
        "Name (_HID, EisaId)" => InvalidName,
        "If (One) {} ElseIf {}" => InvalidName,
        "Return (Local0 ~Local1)" => Expected(")"),
        "Name (DATA, Package () {; 1})" => Expected("a term"),
        "Local0 = 0x1FFFFFFFFFFFFFFFF" => InvalidNumber,
        "Local0 = \"\\q\"" => InvalidEscape,
        "Local0 = \"abc" => UnterminatedText,
        "/* never closed" => UnterminatedComment,
        "Name (DATA, Buffer () {256})" => ValueOutOfRange,
        "Name (DATA, Buffer () {Local0})" => NotConstant,
        "Mutex (MTX0, 16)" => ValueOutOfRange,
        "Mutex (MTX0, Local0)" => NotConstant,
        "Method (MTH0, 1) {} MTH0 ()" => WrongArgumentCount,
        "Method (MTH0, 1) {} Return (MTH0)" => WrongArgumentCount,
        "Add (While (1) {}, 2)" => MisplacedTerm,
        "Case (1) {}" => MisplacedTerm,
        "Name (DATA, EisaId (\"nothing\"))" => InvalidIdentifier,
        "@" => UnexpectedCharacter,
    }
}

#[test]
fn only_blocks_and_semicolons_stand_outside() {
    let source = block("Noop");
    let expected = translate(&source).unwrap();
    assert_eq!(translate(&format!(";{source};;")), Ok(expected));
    for rest in ["}", ";}"] {
        let diagnostic = translate(&format!("{source}{rest}")).unwrap_err();
        assert_eq!(diagnostic.problem, Problem::Expected("a term"), "{rest}");
    }
    let diagnostic = translate(&format!("{source}Noop")).unwrap_err();
    assert_eq!(diagnostic.problem, Problem::MisplacedTerm);
}

#[test]
fn memory_runs_out_where_more_was_needed() {
    let source = "DefinitionBlock (\"\", \"DSDT\", 2, \"\", \"\", 1) {Name (DATA, 5)}";
    let outcomes = (0..8000).map(|length| {
        let mut memory = vec![0x5A; length];
        Program::parse(source, &(), &mut memory).map(|_| ())
    });
    let mut positions: Vec<usize> = outcomes
        .filter_map(Result::err)
        .inspect(|diagnostic| assert_eq!(diagnostic.problem, Problem::OutOfMemory))
        .map(|diagnostic| diagnostic.position)
        .collect();
    positions.dedup();
    let expected = [0, 17, 21, 29, 32, 36, 40, 44, 50, 56, 0, 50];
    assert_eq!(positions, expected);
}

#[test]
fn unfinished_programs_are_refused() {
    let source = block(
        "Method (MAIN, 1, Serialized) {
            If (Arg0 == 1) {Return (\"text\\n\")} Else {Local0 = Arg0 [2]}
            Switch (Arg0) {Case (Package () {2, 3}) {Return (0x12)} Default {Stall (1)}}
            Return (Package () {1, Buffer () {1, 2}, ABCD, 5 + (2 * 3)})
        }
        OperationRegion (REGI, SystemIO, 0, 0x100)
        Field (REGI, AnyAcc, NoLock, Preserve) {FLD0, 8, Offset (4), AccessAs (ByteAcc, 0)}
        External (DEV1, MethodObj, IntObj, {StrObj, {IntObj, StrObj}})
        Name (_CRS, ResourceTemplate () {IRQNoFlags () {1, 2} IO (Decode16, 1, 1, 1, 1, PORT)})
        /* the end */ // of the block",
    );
    let mut memory = used_memory(1 << 15);
    Program::parse(&source, &(), &mut memory).unwrap();
    let end = source.trim_end().len();
    for length in 1..end {
        let outcome = Program::parse(&source[..length], &(), &mut memory);
        let problem = outcome.map(|_| length).unwrap_err().problem;
        assert_ne!(problem, Problem::OutOfMemory, "{length}");
    }
}
