// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that operators and parentheses express every computation, in both notations.

use acpi::bytecode::operation::{Argument, Operation};
use acpi::bytecode::token::Token;
use acpi::language::document::program::Program;

use crate::{Randomness, assert_canonical, compile, encode, is_faithful, seal, used_memory};

fn respell(terms: &str) -> (String, String) {
    let table = seal(*b"DSDT", 2, &compile(terms));
    let mut memory = used_memory(1 << 16);
    let program = Program::decode(&table, &(), &mut memory).unwrap();
    let body = |text: String| {
        let lines = text.lines().skip(1).map(str::trim_start);
        let mut lines: Vec<_> = lines.collect();
        lines.pop();
        lines.join("\n")
    };
    (body(format!("{program}")), body(format!("{program:#}")))
}

macro_rules! spellings {
    ($($source:literal => $symbolic:literal, $functional:literal;)*) => {
        for (source, symbolic, functional) in [$(($source, $symbolic, $functional)),*] {
            let (first, second) = respell(source);
            assert_eq!(first, symbolic, "{source}");
            assert_eq!(second, functional, "{source}");
            assert_eq!(compile(&first), compile(source), "{first}");
            assert_eq!(compile(&second), compile(source), "{second}");
        }
    };
}

#[test]
fn both_notations_are_exact() {
    spellings! {
        "Store (Add (A, B), C)" => "C = (A + B)", "Store (Add (A, B), C)";
        "Add (A, B, C)" => "C = A + B", "Add (A, B, C)";
        "Add (A, B, A)" => "A += B", "Add (A, B, A)";
        "Add (A, B)" => "Add (A, B)", "Add (A, B)";
        "Add (B, A, A)" => "A = B + A", "Add (B, A, A)";
        "Store (A, B)" => "B = A", "Store (A, B)";
        "A = B = C" => "A = B = C", "Store (Store (C, B), A)";
        "A = (B = C + D)" => "A = B = C + D", "Store (Add (C, D, B), A)";
        "Increment (A)" => "A++", "Increment (A)";
        "A = Increment (B)" => "A = Increment (B)", "Store (Increment (B), A)";
        "Divide (A, B, C, D)" => "Divide (A, B, C, D)", "Divide (A, B, C, D)";
        "Divide (A, B, , D)" => "D = A / B", "Divide (A, B, , D)";
        "Divide (A, B, , A)" => "A /= B", "Divide (A, B, , A)";
        "Divide (A, B, C)" => "Divide (A, B, C)", "Divide (A, B, C)";
        "A = Divide (B, C, D)" => "A = Divide (B, C, D)", "Store (Divide (B, C, D), A)";
        "Not (A, B)" => "B = ~A", "Not (A, B)";
        "B = Not (A)" => "B = (~A)", "Store (Not (A), B)";
        "B = LNot (A)" => "B = !A", "Store (LNot (A), B)";
        "LNot (A)" => "LNot (A)", "LNot (A)";
        "LNotEqual (A, B)" => "LNotEqual (A, B)", "LNotEqual (A, B)";
        "Return (A <= B)" => "Return (A <= B)", "Return (LLessEqual (A, B))";
        "Return (!(A <= B))" => "Return (!(A <= B))", "Return (LNot (LLessEqual (A, B)))";
        "Return (!(A && B))" => "Return (!(A && B))", "Return (LNot (LAnd (A, B)))";
        "Return (!~A)" => "Return (!~A)", "Return (LNot (Not (A)))";
        "Return (~(A + B))" => "Return (~(A + B))", "Return (Not (Add (A, B)))";
        "Return (Index (A, 1))" => "Return (A[1])", "Return (Index (A, 1))";
        "Index (A, 1, B)" => "B = A[1]", "Index (A, 1, B)";
        "Index (A, 1)" => "Index (A, 1)", "Index (A, 1)";
        "Return (Index (\"ABCD\", 1))" =>
            "Return (Index (\"ABCD\", 1))", "Return (Index (\"ABCD\", 1))";
        "B = Index (A, 1)" => "B = (A[1])", "Store (Index (A, 1), B)";
        "Store (B, Index (A, 1, C))" => "Index (A, 1, C) = B", "Store (B, Index (A, 1, C))";
        "A[1] = B" => "A[1] = B", "Store (B, Index (A, 1))";
        "A[1] += B" => "A[1] += B", "Add (Index (A, 1), B, Index (A, 1))";
        "Add (DerefOf (Package (2) {1}), 3, DerefOf (Package (2) {1, 2}))" =>
            "DerefOf (Package () {1, 2}) = DerefOf (Package (2) {1}) + 3",
            "Add (DerefOf (Package (2) {1}), 3, DerefOf (Package () {1, 2}))";
        "Add (Index (A, 1, B), 2, Index (A, 1, B))" =>
            "Index (A, 1, B) = (B = A[1]) + 2", "Add (Index (A, 1, B), 2, Index (A, 1, B))";
        "Return (DerefOf (A[1])[2])" =>
            "Return (DerefOf (A[1])[2])", "Return (Index (DerefOf (Index (A, 1)), 2))";
        "Return ((A + B)[1])" => "Return (Index (A + B, 1))", "Return (Index (Add (A, B), 1))";
        "A = ((B[1])[2])" => "A = Index (B[1], 2)", "Store (Index (Index (B, 1), 2), A)";
        "Return (Store (A, B) + C)" => "Return ((B = A) + C)", "Return (Add (Store (A, B), C))";
        "Return (A - (B - C) - D)" =>
            "Return (A - (B - C) - D)",
            "Return (Subtract (Subtract (A, Subtract (B, C)), D))";
        "Return (A * (B + C) << 2 & D | E)" =>
            "Return (A * (B + C) << 2 & D | E)",
            "Return (Or (And (ShiftLeft (Multiply (A, Add (B, C)), 2), D), E))";
        "Return ((A & B) == C)" => "Return ((A & B) == C)", "Return (LEqual (And (A, B), C))";
        "Return (A == (B != C))" => "Return (A == (B != C))", "Return (LEqual (A, LNotEqual (B, C)))";
        "Return (A ^ ^B)" => "Return (A ^ ^B)", "Return (XOr (A, ^B))";
        "A += B += C" => "A += (B += C)", "Add (A, Add (B, C, B), A)";
        "ToInteger (A, B)" => "ToInteger (A, B)", "ToInteger (A, B)";
        "Debug = A" => "Debug = A", "Store (A, Debug)";
        "A[1]++" => "A[1]++", "Increment (Index (A, 1))";
        "Acquire (A, 0xFFFF)" => "Acquire (A, 0xFFFF)", "Acquire (A, 0xFFFF)";
    }
}

const COMPUTATIONS: [Operation; 20] = [
    Operation::Add,
    Operation::Subtract,
    Operation::Multiply,
    Operation::Divide,
    Operation::Modulo,
    Operation::ShiftLeft,
    Operation::ShiftRight,
    Operation::And,
    Operation::Or,
    Operation::ExclusiveOr,
    Operation::Not,
    Operation::LogicalNot,
    Operation::LogicalAnd,
    Operation::LogicalOr,
    Operation::LogicalEqual,
    Operation::LogicalLess,
    Operation::LogicalGreater,
    Operation::Index,
    Operation::Store,
    Operation::Increment,
];

fn computation(randomness: &mut Randomness, depth: usize) -> Vec<u8> {
    let local = 0x60 + randomness.byte() % 8;
    if depth == 0 || randomness.below(4) == 0 {
        return vec![local];
    }
    let operation = COMPUTATIONS[randomness.below(COMPUTATIONS.len())];
    let mut code = encode(&Token::Operation(operation));
    for argument in operation.signature().arguments() {
        match argument {
            Argument::Target if randomness.below(3) != 0 => code.push(0),
            Argument::Target | Argument::SuperName => {
                if randomness.below(3) == 0 {
                    code.push(0x88);
                    code.extend(computation(randomness, depth - 1));
                    code.extend(computation(randomness, depth - 1));
                    code.push(if randomness.below(2) == 0 { 0 } else { local });
                } else {
                    code.push(local);
                }
            }
            _ => code.extend(computation(randomness, depth - 1)),
        }
    }
    code
}

#[test]
fn random_computations_are_exact() {
    let mut randomness = Randomness::new(11);
    for _ in 0..500 {
        let mut code = computation(&mut randomness, 5);
        code.push(0xA4);
        code.extend(computation(&mut randomness, 5));
        code.extend(computation(&mut randomness, 3));
        assert!(is_faithful(&seal(*b"DSDT", 2, &code), &()));
    }
}

#[test]
fn compound_assignments_repeat_their_place() {
    for statement in [
        "Local0 += 1",
        "ABCD[2] += 1",
        "DerefOf (Arg0) += 1",
        "DerefOf (Arg0)[Local1 + 2] <<= 3",
        "DerefOf (\"ABCD\") += 1",
        "DerefOf (Buffer () {0x01, 0x02}) += 1",
        "Local0 = Local1 + 1",
        "DerefOf (\"ABCE\") = DerefOf (\"ABCD\") + 1",
        "ABCD[3] = ABCD[2] + 1",
    ] {
        assert_canonical(statement);
        assert_eq!(respell(statement).0, statement);
    }
}
