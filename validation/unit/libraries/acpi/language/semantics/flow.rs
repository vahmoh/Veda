// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that loops, paths and variables are followed exactly, however deeply they nest.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::mem::take;

use acpi::language::document::diagnostic::Problem;
use acpi::language::document::program::Program;

use crate::{Randomness, block, findings, used_memory};

#[test]
fn paths_without_a_result_are_found() {
    findings! {
        "Method (_STA) { Return (1) }" => ;
        "Method (_STA) { }" => ["_STA" MissingResult];
        "Method (_STA) { Local0 = 1 }" => ["_STA" MissingResult];
        "Method (_STA) { If (1) { Return (1) } }" => ["_STA" MissingResult];
        "Method (_STA) { If (1) { Return (1) } Return (2) }" => ;
        "Method (_STA) { If (1) { Return (1) } Else { Return (2) } }" => ;
        "Method (_STA) { If (1) { Return (1) } Else { Debug = 1 } }" => ["_STA" MissingResult];
        "Method (_STA) { If (1) { Debug = 1 } Else { Return (1) } }" => ["_STA" MissingResult];
        "Method (_STA) { If (1) { Return (1) } ElseIf (2) { Return (2) } Else { Return (3) } }" => ;
        "Method (_STA) { If (1) { Return (1) } ElseIf (2) { Return (2) } }" =>
            ["_STA" MissingResult];
        "Method (_STA) { While (1) { Stall (1) } }" => ;
        "Method (_STA) { While (1) { Break } }" => ["_STA" MissingResult];
        "Method (_STA) { While (1) { While (1) { Break } } }" => ;
        "Method (_STA) { While (1) { While (1) { } Break } }" => ;
        "Method (_STA) { While (1) { While (Timer) { } Break } }" => ["_STA" MissingResult];
        "Method (_STA) { While (1) { While (Timer) { Break } } }" => ;
        "Method (_STA) { While (1) { If (1) { Break } } }" => ["_STA" MissingResult];
        "Method (_STA) { While (Timer) { Return (1) } }" => ["_STA" MissingResult];
        "Method (_STA) { Switch (1) { Case (1) { Return (1) } Default { Return (2) } } }" => ;
        "Method (_STA) { Switch (1) { Case (1) { Return (1) } } }" => ["_STA" MissingResult];
        "Method (_INI) { }" => ;
        "Method (MINE) { }" => ;
    }
}

#[test]
fn ending_is_no_assignment() {
    findings! {
        "Method (MINE) { Return (Local0) }" => ["Local0" MissingValue];
    }
}

#[test]
fn nested_methods_have_paths_of_their_own() {
    findings! {
        "Method (_STA) { Method (MINE) { Return (1) } }" => ["_STA" MissingResult];
        "Method (_STA) { Method (MINE) { } Return (1) }" => ;
        "Method (_STA) { Method (_TMP) { } Return (1) }" => ["_TMP" MissingResult];
        "Method (_STA) { While (1) { Method (MINE) { Break } } }" => ["Break" MisplacedBreak];
        "Method (_STA) { While (1) { Method (MINE) { While (1) { Break } } } }" => ;
        "Method (_STA) { While (1) { Method (MINE) { } Break } }" => ["_STA" MissingResult];
        "Method (MINE) { Local0 = 1 Method (YOUR) { Debug = Local0 } Debug = Local0 }" =>
            ["Local0" MissingValue];
        "Method (MINE) { Method (YOUR) { Local0 = 1 } Debug = Local0 }" =>
            ["Local0" MissingValue];
        "Method (ONE1) { Method (TWO2) { Method (_STA) { Return (1) } } Return (1) }" => ;
        "Method (_TMP) { Method (TWO2) { Method (THR3) { } } Return (1) }" => ;
    }
}

#[test]
fn loops_end_where_they_close() {
    findings! {
        "Method (MINE) { While (Timer) { } Break }" => ["Break" MisplacedBreak];
        "Method (MINE) { While (Timer) { } Continue }" => ["Continue" MisplacedBreak];
        "Method (MINE) { While (Timer) { While (Timer) { } Continue } }" => ;
    }
}

#[test]
fn late_loops_are_judged_like_early_ones() {
    let start = "Noop ".repeat(140_000);
    let source = block(&format!(
        "Method (MINE) {{ {start} For (,,) {{ If (Timer) {{ Continue }} }} Debug = 1 }}"
    ));
    let mut memory = used_memory(1 << 23);
    let program = Program::parse(&source, &(), &mut memory).unwrap();
    let findings: Vec<_> = program.inspect().map(|finding| finding.problem).collect();
    assert_eq!(findings, [Problem::UnreachableTerm]);
}

#[test]
fn unreachable_terms_are_found_once() {
    findings! {
        "Method (MINE) { Return (1) Debug = 1 Debug = 2 }" => ["=" UnreachableTerm];
        "Method (MINE) { Return (1) Return (2) Debug = 2 }" =>
            ["Return" UnreachableTerm] ["=" UnreachableTerm];
        "Method (MINE) { While (Timer) { Continue Debug = 1 } }" => ["=" UnreachableTerm];
        "Method (MINE) { While (Timer) { Return (1) Break } }" => ;
        "Method (MINE) { While (1) { } Debug = 1 }" => ["=" UnreachableTerm];
        "Method (MINE) { If (1) { Return (1) } Else { Return (2) } Debug = 1 }" =>
            ["=" UnreachableTerm];
        "Method (MINE) { If (1) { Return (1) } Debug = 1 }" => ;
    }
}

#[test]
fn variables_need_a_value() {
    findings! {
        "Method (MINE) { Debug = Local0 }" => ["Local0" MissingValue];
        "Method (MINE) { Debug = Local0 Local0 = 1 Debug = Local0 }" => ["Local0" MissingValue];
        "Method (MINE) { Local1 = 1 Debug = Local0 Debug = Local0 }" => ["Local0" MissingValue];
        "Method (MINE) { Debug = Arg0 }" => ["Arg0" MissingValue];
        "Method (MINE, 1) { Debug = Arg0 }" => ;
        "Method (MINE, 1) { Debug = Arg1 }" => ["Arg1" MissingValue];
        "Method (MINE, 7) { Debug = Arg6 }" => ;
        "Method (MINE, 1) { Arg1 = 1 Debug = Arg1 }" => ;
        "Method (MINE) { Local2++ Debug = Local2 }" => ["Local2" MissingValue];
        "Method (MINE) { Local2 = 1 Local2-- }" => ;
        "Method (MINE) { Local0 += 1 Local1 <<= 2 Local2 = Local2 Local3 = 1 + Local3 }" =>
            ["Local0" MissingValue]
            ["Local1" MissingValue]
            ["Local2" MissingValue]
            ["Local3" MissingValue];
        "Method (MINE, 1) { Local1 = Arg0 + Arg0 Arg0 += 1 Local1 += Arg0 }" => ;
        "Method (MINE) { Debug = SizeOf (Local0) Notify (Local1, 1) Unload (Local2) }" =>
            ["Local0" MissingValue]
            ["Local1" MissingValue]
            ["Local2" MissingValue];
        "Method (MINE) { Signal (Local0) Reset (Local1) Release (Local2) }" =>
            ["Local0" MissingValue]
            ["Local1" MissingValue]
            ["Local2" MissingValue];
        "Method (MINE) { Store (1, Local0) CopyObject (1, Local1) Debug = Local0 + Local1 }" => ;
        "Method (MINE) { Divide (5, 2, Local7, Local6) Debug = Local7 + Local6 }" => ;
        "Method (MINE) { Debug = RefOf (Local5) Debug = Local5 }" => ;
        "Method (MINE) { Debug = ObjectType (Arg3) }" => ;
        "Method (MINE) { Return (1) Debug = Local0 }" =>
            ["=" UnreachableTerm]
            ["Local0" MissingValue];
        "Debug = Local0 Local0 = 1 Scope (\\_SB) { Debug = Local0 }" => ["Local0" MissingValue];
        "Debug = Arg0" => ["Arg0" MissingValue];
    }
}

#[test]
fn variables_need_a_value_on_some_path() {
    findings! {
        "Method (MINE) { If (Timer) { Local0 = 1 } Debug = Local0 }" => ;
        "Method (MINE) { If (Timer) { Local0 = 1 Return (1) } Debug = Local0 }" =>
            ["Local0" MissingValue];
        "Method (MINE) { If (Timer) { Local0 = 1 } Else { Debug = Local0 } }" =>
            ["Local0" MissingValue];
        "Method (MINE) { If (Timer) { Debug = Local0 } Else { Debug = Local0 } Debug = Local0 }" =>
            ["Local0" MissingValue]
            ["Local0" MissingValue];
        "Method (MINE) { If (Timer) { Local0 = 1 } Else { Return (1) } Debug = Local0 }" => ;
        "Method (MINE) { If (Timer) { Return (1) } Else { Local0 = 1 } Debug = Local0 }" => ;
        "Method (MINE) { If (Timer) { } Else { Local0 = 1 Return (1) } Debug = Local0 }" =>
            ["Local0" MissingValue];
        "Method (MINE) { If (Timer) { } ElseIf (Timer) { Local0 = 1 } Debug = Local0 }" => ;
        "Method (MINE) { Local0 = 1 Else { Debug = Local0 } }" => ["Else" MisplacedElse];
        "Method (MINE) { If (CondRefOf (MINE, Local0)) { Debug = SizeOf (Local0) } }" => ;
        "Method (MINE) { If (Local0 = Timer) { } Else { Debug = Local0 } }" => ;
        "Method (MINE) { If (Local0) { Local0 = 1 } Else { Debug = Local0 } }" =>
            ["Local0" MissingValue];
    }
}

#[test]
fn loops_give_values_to_their_next_round() {
    findings! {
        "Method (MINE) { While (Timer) { Debug = Local0 Local0 = 1 } }" => ;
        "Method (MINE) { While (Timer) { Debug = Local0 } Local0 = 1 }" => ["Local0" MissingValue];
        "Method (MINE) { While (Timer) { Debug = Local0 Debug = RefOf (Local0) } }" => ;
        "Method (MINE) { While (Timer) { While (Timer) { Debug = Local0 } Local0 = 1 } }" => ;
        "Method (MINE) { While (Timer) { Local0 = 1 Break } Debug = Local0 }" => ;
        "Method (MINE) { While (Local0 < 5) { Local0 = 1 } }" => ["Local0" MissingValue];
        "Method (MINE) { While (Timer) { While (Local0 < 5) { Local0 = 1 } } }" => ;
        "Method (MINE) { While (Local0 = Timer) { Debug = Local0 } Debug = Local0 }" => ;
        "Method (MINE) { While (Timer) { Local0++ Local0 += 1 } Debug = Local0 }" =>
            ["Local0" MissingValue];
        "Method (MINE) { While (Timer) { Local0 += 1 } While (Timer) { Local1 = 1 Local1++ } }" =>
            ["Local0" MissingValue];
        "Method (MINE) { For (Local0 = 0, Local0 < 5, Local0++) { Local1 += Local0 } }" =>
            ["Local1" MissingValue];
        "Method (MINE) { For (, Local0 < 5, Local0++) { } }" => ["Local0" MissingValue];
        "Method (MINE) { Switch (Local0) { Case (1) { Debug = Local1 } } }" =>
            ["Local0" MissingValue]
            ["Local1" MissingValue];
        "Method (MINE, 1) { Switch (Arg0) { Case (1) { Local0 = 1 } } Debug = Local0 }" => ;
        "Method (MINE) { While (Timer) { Method (YOUR) { Debug = Local0 } Local0 = 1 } }" =>
            ["Local0" MissingValue];
    }
}

#[test]
fn every_table_has_variables_of_its_own() {
    let source = block("Debug = Local0 Local1 = 1") + &block("Debug = Local0 Debug = Local1");
    let mut memory = used_memory(1 << 16);
    let program = Program::parse(&source, &(), &mut memory).unwrap();
    let findings: Vec<_> = program.inspect().map(|finding| finding.problem).collect();
    assert_eq!(findings, [Problem::MissingValue; 3]);
}

const VARIABLES: usize = 2;

enum Statement {
    Assignment(usize),
    Use(usize, usize),
    Condition(Vec<Self>),
    Alternative(Vec<Self>, Vec<Self>),
    Loop(Vec<Self>),
    Break,
    Continue,
    Return,
}

fn write_statements(
    randomness: &mut Randomness,
    source: &mut String,
    (depth, cycles): (usize, usize),
) -> Vec<Statement> {
    let mut statements = Vec::new();
    for _ in 0..=randomness.below(4) {
        let variable = randomness.below(VARIABLES);
        let choice = randomness.below(if depth == 0 { 8 } else { 14 });
        let mut write_block = |head: &str, cycles: usize| {
            source.push_str(head);
            let statements = write_statements(randomness, source, (depth - 1, cycles));
            source.push_str("}\n");
            statements
        };
        statements.push(match choice {
            0 | 1 => {
                writeln!(source, "Local{variable} = 1").unwrap();
                Statement::Assignment(variable)
            }
            5 if cycles > 0 => {
                source.push_str("Break\n");
                Statement::Break
            }
            6 if cycles > 0 => {
                source.push_str("Continue\n");
                Statement::Continue
            }
            7 if depth < 3 => {
                source.push_str("Return (1)\n");
                Statement::Return
            }
            2..=7 => {
                source.push_str("Debug = ");
                let position = source.len();
                writeln!(source, "Local{variable}").unwrap();
                Statement::Use(variable, position)
            }
            8 | 9 => Statement::Condition(write_block("If (Timer) {\n", cycles)),
            10 | 11 => {
                let first = write_block("If (Timer) {\n", cycles);
                Statement::Alternative(first, write_block("Else {\n", cycles))
            }
            _ => Statement::Loop(write_block("While (Timer) {\n", cycles + 1)),
        });
    }
    statements
}

type States = BTreeSet<[bool; 2 * VARIABLES]>;

#[derive(Default)]
struct Paths {
    uses: BTreeMap<usize, (usize, States)>,
    breaks: States,
    continues: States,
    has_loops: bool,
}

fn with(states: &States, variable: usize, is_assigned: bool) -> States {
    let update = |state: &[bool; 2 * VARIABLES]| {
        let mut state = *state;
        state[variable] |= is_assigned;
        state[VARIABLES + variable] = true;
        state
    };
    states.iter().map(update).collect()
}

impl Paths {
    fn follow(&mut self, statements: &[Statement], mut states: States) -> States {
        for statement in statements {
            states = match statement {
                Statement::Assignment(variable) => with(&states, *variable, true),
                Statement::Use(variable, position) => {
                    let (name, seen) = self.uses.entry(*position).or_default();
                    *name = *variable;
                    seen.extend(&states);
                    with(&states, *variable, false)
                }
                Statement::Condition(block) => &self.follow(block, states.clone()) | &states,
                Statement::Alternative(first, second) => {
                    &self.follow(first, states.clone()) | &self.follow(second, states)
                }
                Statement::Loop(block) => self.repeat(block, states),
                Statement::Break => {
                    self.breaks.append(&mut states);
                    States::new()
                }
                Statement::Continue => {
                    self.continues.append(&mut states);
                    States::new()
                }
                Statement::Return => States::new(),
            }
        }
        states
    }

    fn repeat(&mut self, block: &[Statement], mut states: States) -> States {
        self.has_loops = true;
        let outside = (take(&mut self.breaks), take(&mut self.continues));
        loop {
            let mut next = &self.follow(block, states.clone()) | &states;
            next.append(&mut self.continues);
            if next == states {
                break;
            }
            states = next;
        }
        states.append(&mut self.breaks);
        (self.breaks, self.continues) = outside;
        states
    }
}

#[test]
fn random_methods_are_judged_like_by_walking_every_path() {
    let mut randomness = Randomness::new(30);
    let mut counts = [0; 2];
    for _ in 0..4000 {
        let mut source = block("Method (MINE) {\n");
        let start = source.find("{\n\n}").unwrap() + 2;
        source.truncate(start);
        let statements = write_statements(&mut randomness, &mut source, (3, 0));
        source.push_str("}\n}\n");
        let mut paths = Paths::default();
        paths.follow(&statements, States::from([[false; 2 * VARIABLES]]));
        let mut memory = used_memory(1 << 16);
        let program = Program::parse(&source, &(), &mut memory).unwrap();
        let findings = program.inspect();
        let findings = findings.filter(|finding| finding.problem == Problem::MissingValue);
        let findings: BTreeSet<_> = findings.map(|finding| finding.position).collect();
        for (position, (variable, states)) in &paths.uses {
            let is_found = findings.contains(position);
            let may_have = |offset: usize| states.iter().any(|state| state[offset + variable]);
            if is_found && !states.is_empty() {
                assert!(!may_have(0), "{position} {source}");
            }
            if !paths.has_loops && !states.is_empty() {
                assert_eq!(is_found, !may_have(VARIABLES), "{position} {source}");
            }
            counts[usize::from(is_found)] += 1;
        }
    }
    assert!(counts.iter().all(|count| *count > 1000), "{counts:?}");
}
