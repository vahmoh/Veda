// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that declarations of external objects are gathered where no interpreter ever looks.

use acpi::bytecode::assembly::Term;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::language::document::diagnostic::Problem;
use acpi::language::document::program::Program;

use crate::{
    Laboratory, assemble, block, compile, invoke, is_faithful, name, path, print, print_terms,
    problems, rewrite, seal, store, translations, used_memory, write,
};

fn hidden(term: impl Term) -> impl Term {
    Operation::If.of((0_u8, term))
}

fn external(name: &str, kind: u8, arguments: u8) -> impl Term {
    Operation::External.of((path(name), kind, arguments))
}

#[test]
fn neighbors_share_a_block() {
    translations! {
        "External (ABCD)" => Operation::If.of((0_u8, external("ABCD", 0, 0))),
        "External (\\_SB.ABCD, DeviceObj) External (MTH0, MethodObj, IntObj, {IntObj, StrObj})" => {
            Operation::If.of((0_u8, (external("\\_SB.ABCD", 6, 0), external("MTH0", 8, 2))))
        },
        "External (AAAA) Name (DATA, 1) External (BBBB)" => {
            let first = Operation::If.of((0_u8, external("AAAA", 0, 0)));
            let second = Operation::If.of((0_u8, external("BBBB", 0, 0)));
            (first, name("DATA", 1_u8), second)
        },
        "External (AAAA) If (Zero) {External (BBBB) External (CCCC)} External (DDDD)" => {
            let first = (external("AAAA", 0, 0), external("BBBB", 0, 0));
            let second = (external("CCCC", 0, 0), external("DDDD", 0, 0));
            Operation::If.of((0_u8, (first, second)))
        },
        "If (Zero) {External (AAAA) External (BBBB)}
            If (Zero) {External (CCCC) External (DDDD)}
            External (EEEE)" => {
            let first = (external("AAAA", 0, 0), external("BBBB", 0, 0));
            let second = (external("CCCC", 0, 0), external("DDDD", 0, 0));
            hidden((first, second, external("EEEE", 0, 0)))
        },
        "Scope (\\_SB) {External (AAAA) Method (MAIN) {External (BBBB)}}" => {
            let inner = Operation::If.of((0_u8, external("BBBB", 0, 0)));
            let first = Operation::If.of((0_u8, external("AAAA", 0, 0)));
            let method = Operation::Method.of((path("MAIN"), 0_u8, (inner,)));
            Operation::Scope.of((path("\\_SB"), (first, method)))
        },
    }
}

#[test]
fn other_conditions_stay_as_they_are() {
    translations! {
        "If (Zero) {} External (AAAA)" => {
            (hidden(()), hidden(external("AAAA", 0, 0)))
        },
        "If (Zero) {Local0 = 1} External (AAAA)" => {
            (hidden(store(1_u8, Token::Local(0))), hidden(external("AAAA", 0, 0)))
        },
        "If (Zero) {External (AAAA)} Else {Local0 = 1}" => {
            let inner = Operation::If.of((0_u8, external("AAAA", 0, 0)));
            let other = Operation::Else.of((store(1_u8, Token::Local(0)),));
            (Operation::If.of((0_u8, inner)), other)
        },
        "If (One) {External (AAAA)}" => {
            Operation::If.of((1_u8, hidden(external("AAAA", 0, 0))))
        },
        "While (Zero) {External (AAAA)}" => {
            Operation::While.of((0_u8, hidden(external("AAAA", 0, 0))))
        },
        "If (Zero) {Local0 = 1 External (AAAA)}" => {
            let first = store(1_u8, Token::Local(0));
            Operation::If.of((0_u8, (first, hidden(external("AAAA", 0, 0)))))
        },
        "If (Zero) {External (AAAA) Local0 = 1}" => {
            let last = store(1_u8, Token::Local(0));
            Operation::If.of((0_u8, (hidden(external("AAAA", 0, 0)), last)))
        },
    }
}

#[test]
fn the_first_call_completes_them() {
    translations! {
        "External (MTH0, MethodObj) MTH0 (1, 2)" => {
            (hidden(external("MTH0", 8, 2)), invoke("MTH0", (1_u8, 2_u8)))
        },
        "MTH0 (1) External (MTH0) MTH0 (1, 2)" => {
            let early = invoke("MTH0", (1_u8,));
            (early, hidden(external("MTH0", 8, 2)), invoke("MTH0", (1_u8, 2_u8)))
        },
        "External (MTH0) MTH0 ()" => (hidden(external("MTH0", 8, 0)), path("MTH0")),
        "External (MTH0) Debug = MTH0" => {
            (hidden(external("MTH0", 0, 0)), store(path("MTH0"), Token::Debug))
        },
        "External (MTH0, UnknownObj, , {IntObj}) MTH0 (1)" => {
            (hidden(external("MTH0", 0, 1)), invoke("MTH0", (1_u8,)))
        },
        "Method (MTH0, 2) {} External (MTH0) MTH0 (1, 2)" => {
            let method = Operation::Method.of((path("MTH0"), 2_u8, ()));
            (method, hidden(external("MTH0", 8, 2)), invoke("MTH0", (1_u8, 2_u8)))
        },
        "External (\\_OSI, MethodObj) _OSI (One)" => {
            (hidden(external("\\_OSI", 8, 1)), invoke("_OSI", (1_u8,)))
        },
        "External (MTH0, MethodObj) External (MTH0)" => {
            hidden((external("MTH0", 8, 0), external("MTH0", 8, 0)))
        },
        "External (MTH0) External (MTH0, MethodObj)" => {
            hidden((external("MTH0", 0, 0), external("MTH0", 8, 0)))
        },
        "External (MTH0) If (CondRefOf (MTH0)) {MTH0 (1)}" => {
            let condition = Operation::ConditionalReferenceOf.of((path("MTH0"), ()));
            let branch = Operation::If.of((condition, invoke("MTH0", (1_u8,))));
            (hidden(external("MTH0", 8, 1)), branch)
        },
        "External (MTH0) Alias (MTH0, MTH1) MTH1 (1)" => {
            let alias = Operation::Alias.of((path("MTH0"), path("MTH1")));
            (hidden(external("MTH0", 8, 1)), alias, invoke("MTH1", (1_u8,)))
        },
        "External (MTH0, MethodObj) MTH0 (1) Method (MTH0, 3) {}" => {
            let method = Operation::Method.of((path("MTH0"), 3_u8, ()));
            (hidden(external("MTH0", 8, 1)), invoke("MTH0", (1_u8,)), method)
        },
        "External (MTH0, MethodObj, , {IntObj}) External (MTH0) Method (MTH0, 3) {}" => {
            let method = Operation::Method.of((path("MTH0"), 3_u8, ()));
            (hidden((external("MTH0", 8, 1), external("MTH0", 8, 1))), method)
        },
    }
    problems! {
        "External (MTH0, MethodObj) MTH0 (1) MTH0 (1, 2)" => WrongArgumentCount,
        "External (MTH0) Debug = MTH0 MTH0 (1)" => WrongArgumentCount,
        "External (MTH0, MethodObj) MTH0 (1) Debug = MTH0" => WrongArgumentCount,
        "External (MTH0, MethodObj, , {}) MTH0 (1)" => WrongArgumentCount,
        "External (MTH0, MethodObj) Name (PACK, Package () {MTH0}) MTH0 (1) MTH0 ()" =>
            WrongArgumentCount,
    }
}

#[test]
fn the_surroundings_complete_them() {
    let mut laboratory = Laboratory::from_source("Method (MTH0, 3) {} Name (DATA, 1)");
    let (machine, _) = laboratory.boot();
    let translate = |source: &str| {
        let source = block(source);
        let mut memory = used_memory(1 << 14);
        let program = Program::parse(&source, &machine, &mut memory);
        program.map(|program| write(&program)[36..].to_vec())
    };
    for (source, kind, arguments) in [
        ("External (MTH0)", 8, 3),
        ("External (MTH0, MethodObj)", 8, 3),
        ("External (MTH0, MethodObj, , {IntObj})", 8, 1),
        ("External (MTH0, IntObj, , {})", 1, 0),
        ("External (DATA)", 0, 0),
        ("External (GONE, MethodObj)", 8, 0),
    ] {
        let name = &source[10..14];
        let expected = Operation::If.of((0_u8, external(name, kind, arguments)));
        assert_eq!(translate(source), Ok(assemble(expected)), "{source}");
    }
    let refuse = |source: &str| translate(source).unwrap_err().problem;
    assert_eq!(
        refuse("External (MTH0) MTH0 (1)"),
        Problem::WrongArgumentCount
    );
    assert_eq!(refuse("MTH0 (1)"), Problem::WrongArgumentCount);
    assert_eq!(refuse("Debug = MTH0"), Problem::WrongArgumentCount);
    assert_eq!(refuse("DATA (1)"), Problem::NotCallable);
    for source in ["MTH0 (1, 2, 3)", "Debug = DATA", "CondRefOf (MTH0, Local0)"] {
        assert!(translate(source).is_ok(), "{source}");
    }
}

#[test]
fn machine_code_keeps_what_it_announces() {
    let terms = "Method (MTH0, 2) {} External (MTH0) External (MTH0, MethodObj) MTH0 (1, 2)";
    let mut laboratory = Laboratory::from_source("Method (MTH1, 3) {}");
    let (machine, _) = laboratory.boot();
    let counts = |code: &[u8]| {
        let externals = code.windows(7).filter(|bytes| bytes[0] == 0x15);
        externals
            .map(|bytes| (bytes[5], bytes[6]))
            .collect::<Vec<_>>()
    };
    assert_eq!(counts(&compile(terms)), [(8, 2), (8, 2)]);
    for (kind, arguments) in [(0, 0), (8, 0), (0, 3), (1, 0)] {
        for name in ["MTH0", "MTH1"] {
            let method = Operation::Method.of((path("MTH0"), 3_u8, ()));
            let terms = (method, hidden(external(name, kind, arguments)));
            let table = seal(*b"SSDT", 2, &assemble(terms));
            assert_eq!(rewrite(&table, &machine), Ok(table), "{name} {kind}");
        }
    }
}

#[test]
fn a_missing_count_never_replaces_an_announced_one() {
    let mut laboratory = Laboratory::from_source("Method (MTH1, 3) {}");
    let (machine, _) = laboratory.boot();
    let announcements = [(0, 0), (0, 3), (8, 0), (8, 1), (8, 3), (1, 0)];
    for name in ["MTH0", "MTH1"] {
        for (kind, arguments) in announcements {
            for (other_kind, other_arguments) in announcements {
                let first = external(name, kind, arguments);
                let second = external(name, other_kind, other_arguments);
                let table = seal(*b"SSDT", 2, &assemble(hidden((first, second))));
                assert!(is_faithful(&table, &()));
                assert!(is_faithful(&table, &machine));
            }
        }
    }
}

#[test]
fn no_method_takes_more_than_seven_arguments() {
    let numbers = (1_u8, 2_u8, 3_u8, 4_u8, 5_u8, 6_u8, 7_u8);
    for arguments in [7, 8, 37, 255] {
        let declaration = hidden(external("MTH0", 8, arguments));
        let table = seal(
            *b"SSDT",
            2,
            &assemble((declaration, invoke("MTH0", numbers))),
        );
        assert!(print(&table, &()).ends_with("\n    MTH0 (1, 2, 3, 4, 5, 6, 7)\n}\n"));
        assert!(is_faithful(&table, &()), "{arguments}");
    }
}

#[test]
fn only_a_deviating_zero_is_spelled_out() {
    let method = Operation::Method.of((path("MTH0"), 2_u8, ()));
    let externals = (
        external("MTH0", 0, 0),
        external("MTH0", 8, 0),
        external("MTH0", 8, 2),
        external("MTH1", 8, 0),
        external("MTH1", 0, 0),
        external("DATA", 0, 0),
    );
    let text = [
        "Method (MTH0, 2) {}",
        "",
        "External (MTH0, UnknownObj, , {})",
        "External (MTH0, MethodObj, , {})",
        "External (MTH0, MethodObj, , {UnknownObj, UnknownObj})",
        "External (MTH1, MethodObj)",
        "External (MTH1, UnknownObj, , {})",
        "External (DATA)",
    ];
    assert_eq!(print_terms(&(method, hidden(externals))), text.join("\n"));
}

#[test]
fn interpreters_never_see_them() {
    let code = compile("External (ABCD, IntObj) Method (MAIN) { External (EFGH) Return (7) }");
    assert_eq!(Laboratory::from_code(2, &code).call("MAIN", &[]), "0x7");
}
