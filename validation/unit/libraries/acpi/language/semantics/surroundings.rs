// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that programs see the names of the machine around them, in both languages.

use acpi::language::document::diagnostic::{Diagnostic, Problem};
use acpi::language::document::program::Program;

use crate::{Laboratory, assemble, block, device, method, name, seal, used_memory};

fn surroundings() -> Laboratory {
    Laboratory::new((
        name("DATA", 1_u8),
        device("\\_SB.DEV0", (method("HELP", 2, ()), name("INFO", 2_u8))),
    ))
}

fn problems(source: &str) -> Result<Vec<Problem>, Problem> {
    let mut laboratory = surroundings();
    let (machine, _) = laboratory.boot();
    let source = block(source);
    let mut memory = used_memory(1 << 14);
    let program = Program::parse(&source, &machine, &mut memory);
    let program = program.map_err(|diagnostic| diagnostic.problem)?;
    let problems = program.inspect().map(|diagnostic| diagnostic.problem);
    Ok(problems.collect())
}

#[test]
fn names_around_the_program_are_defined() {
    for (source, expected) in [
        ("Debug = DATA", vec![]),
        ("Debug = MORE", vec![Problem::UndefinedName]),
        ("Scope (\\_SB.DEV0) { Debug = INFO Debug = DATA }", vec![]),
        ("Method (\\_SB.DEV0.MINE) { Debug = INFO }", vec![]),
        (
            "Method (\\_SB.MINE) { Debug = INFO }",
            vec![Problem::UndefinedName],
        ),
        ("Method (\\_SB.MINE) { Debug = ^DEV0.INFO }", vec![]),
        (
            "Method (\\_SB.DEV0.MINE) { Debug = ^INFO Debug = ^^DATA }",
            vec![Problem::UndefinedName],
        ),
        ("Method (\\_SB.DEV0.MINE) { Debug = ^^^DATA }", vec![]),
        (
            "Method (\\_SB.DEV0.MINE) { Debug = \\_SB.DEV0.INFO }",
            vec![],
        ),
    ] {
        assert_eq!(problems(source), Ok(expected), "{source}");
    }
}

#[test]
fn methods_around_the_program_are_called_correctly() {
    for (source, expected) in [
        ("Method (\\_SB.DEV0.MINE) { HELP (1, 2) }", Ok(vec![])),
        ("Method (\\_SB.DEV0.MINE) { HELP (DATA, INFO) }", Ok(vec![])),
        (
            "Scope (\\_SB) { ThermalZone (MORE) { Scope (DEV0) { HELP (DATA, INFO) } } }",
            Ok(vec![]),
        ),
        (
            "Method (\\_SB.DEV0.MINE) { HELP (1) }",
            Err(Problem::WrongArgumentCount),
        ),
        (
            "Method (\\_SB.DEV0.MINE) { HELP () }",
            Err(Problem::WrongArgumentCount),
        ),
        (
            "Method (\\_SB.DEV0.MINE) { INFO (1) }",
            Err(Problem::NotCallable),
        ),
        (
            "Method (\\_SB.DEV0.MINE) { NONE (1) }",
            Ok(vec![Problem::UndefinedName]),
        ),
    ] {
        assert_eq!(problems(source), expected, "{source}");
    }
}

#[test]
fn own_names_hide_those_around() {
    let source = "Scope (\\_SB.DEV0) { Method (HELP, 1) { } Method (MINE) { HELP (1) } }";
    assert_eq!(problems(source), Ok(vec![]));
    let source = "Method (\\HELP, 1) { } Method (\\_SB.DEV0.MINE) { HELP (1) }";
    assert_eq!(problems(source), Err(Problem::WrongArgumentCount));
}

#[test]
fn a_program_without_surroundings_is_alone() {
    let source = block("Debug = DATA");
    let mut memory = used_memory(1 << 12);
    let program = Program::parse(&source, &(), &mut memory).unwrap();
    let expected = Diagnostic {
        position: source.find("DATA").unwrap(),
        problem: Problem::UndefinedName,
    };
    assert!(program.inspect().eq([expected]));
}

#[test]
fn machine_code_sees_the_same_names() {
    let mut laboratory = surroundings();
    let (machine, _) = laboratory.boot();
    let terms = method("\\_SB.DEV0.MINE", 0, crate::give(crate::path("INFO")));
    let table = seal(*b"SSDT", 2, &assemble(terms));
    let mut memory = used_memory(1 << 12);
    let program = Program::decode(&table, &machine, &mut memory).unwrap();
    assert_eq!(program.inspect().count(), 0);
    let mut memory = used_memory(1 << 12);
    let program = Program::decode(&table, &(), &mut memory).unwrap();
    let expected = [38, 55].map(|position| Diagnostic {
        position,
        problem: Problem::UndefinedName,
    });
    assert!(program.inspect().eq(expected));
}
