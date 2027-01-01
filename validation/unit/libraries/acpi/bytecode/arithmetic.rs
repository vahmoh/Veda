// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that constants are evaluated exactly as the interpreter evaluates them later.

use acpi::bytecode::assembly::Term;
use acpi::bytecode::operation::Operation;

use crate::{Randomness, assemble, compile, evaluate, name, translations};

const BINARY: [(&str, Operation); 16] = [
    ("Add", Operation::Add),
    ("Subtract", Operation::Subtract),
    ("Multiply", Operation::Multiply),
    ("Mod", Operation::Modulo),
    ("And", Operation::And),
    ("NAnd", Operation::NotAnd),
    ("Or", Operation::Or),
    ("NOr", Operation::NotOr),
    ("XOr", Operation::ExclusiveOr),
    ("ShiftLeft", Operation::ShiftLeft),
    ("ShiftRight", Operation::ShiftRight),
    ("LAnd", Operation::LogicalAnd),
    ("LOr", Operation::LogicalOr),
    ("LEqual", Operation::LogicalEqual),
    ("LGreater", Operation::LogicalGreater),
    ("LLess", Operation::LogicalLess),
];

const UNARY: [(&str, Operation); 6] = [
    ("Not", Operation::Not),
    ("FindSetLeftBit", Operation::FindSetLeftBit),
    ("FindSetRightBit", Operation::FindSetRightBit),
    ("FromBCD", Operation::FromBinaryCodedDecimal),
    ("ToBCD", Operation::ToBinaryCodedDecimal),
    ("LNot", Operation::LogicalNot),
];

fn number(randomness: &mut Randomness) -> u64 {
    let value = randomness.next();
    match randomness.next() % 6 {
        0 => 0,
        1 => u64::MAX,
        2 => value % 70,
        3 => value & 0xFFFF_FFFF,
        4 => value & 0x9999_9999,
        _ => value,
    }
}

fn check(source: &str, operation: impl Term) {
    let folded = compile(&format!("Name (FOLD, {source})"));
    let outcome = evaluate(Operation::Return.of((&operation,)));
    let expected = if outcome.starts_with(|character: char| character.is_ascii_digit()) {
        compile(&format!("Name (FOLD, {outcome})"))
    } else {
        assemble(name("FOLD", operation))
    };
    assert_eq!(folded, expected, "{source}");
}

#[test]
fn constants_have_their_values() {
    translations! {
        "Name (FOLD, 0 && 1)" => name("FOLD", 0_u8),
        "Name (FOLD, 1 && 0)" => name("FOLD", 0_u8),
        "Name (FOLD, 1 && 2)" => name("FOLD", u64::MAX),
        "Name (FOLD, 0 || 2)" => name("FOLD", u64::MAX),
        "Name (FOLD, 2 || 0)" => name("FOLD", u64::MAX),
        "Name (FOLD, 0 || 0)" => name("FOLD", 0_u8),
        "Name (FOLD, ToInteger (7))" => name("FOLD", 7_u8),
        "Name (FOLD, FindSetRightBit (0))" => name("FOLD", 0_u8),
        "Name (FOLD, FindSetRightBit (8))" => name("FOLD", 4_u8),
        "Name (FOLD, FindSetLeftBit (9))" => name("FOLD", 4_u8),
    }
}

#[test]
fn constants_equal_what_the_interpreter_computes() {
    let mut randomness = Randomness::new(0x5EED);
    for _ in 0..40 {
        let [left, right] = [number(&mut randomness), number(&mut randomness)];
        for (word, operation) in BINARY {
            let source = format!("{word} ({left:#x}, {right:#x})");
            if operation.signature().arguments().count() == 2 {
                check(&source, operation.of((left, right)));
            } else {
                check(&source, operation.of((left, right, ())));
            }
        }
        for (word, operation) in UNARY {
            let source = format!("{word} ({left:#x})");
            if operation.signature().arguments().count() == 1 {
                check(&source, operation.of((left,)));
            } else {
                check(&source, operation.of((left, ())));
            }
        }
    }
}
