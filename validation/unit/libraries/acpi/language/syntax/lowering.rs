// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of statements without an operation of their own: what they become and still do.

use acpi::bytecode::assembly::Term;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;

use crate::{
    Laboratory, assemble, compile, method, name, path, problems, run, runs, store, translations,
};

const LAST: Token<'static> = Token::Local(7);
const FLAG: Token<'static> = Token::Local(6);

fn equality(subject: impl Term, value: u8) -> impl Term {
    Operation::LogicalEqual.of((subject, value))
}

fn choice(subject: impl Term + Copy) -> impl Term {
    let second = Operation::If.of((equality(subject, 2), ()));
    let first = Operation::If.of((equality(subject, 1), ()));
    (first, Operation::Else.of((second,)))
}

#[test]
fn counted_loops_become_loops() {
    let index = Token::Local(0);
    let less = Operation::LogicalLess.of((index, 5_u8));
    let step = Operation::Increment.of((index,));
    translations! {
        "For (Local0 = 0, Local0 < 5, Local0++) {Local1 = Local0}" => {
            let body = (store(index, Token::Local(1)), step);
            (store(0_u8, index), Operation::While.of((less, body)))
        },
        "For (,,) {Break}" => Operation::While.of((1_u8, Operation::Break.of(()))),
    }
    assert_eq!(
        run(
            "Local1 = 0 For (Local0 = 0, Local0 < 10, Local0++) {Local1 += Local0} Return (Local1)"
        ),
        "0x2D"
    );
    assert_eq!(
        run("Local1 = 0
            For (Local0 = 0, Local0 < 10, Local0++) {
                If (Local0 & 1) {Continue}
                If (Local0 > 6) {Break}
                Local1 += Local0
            }
            Return (Local1)"),
        "0xC"
    );
}

#[test]
fn switches_compare_their_subject() {
    let equals = |value: u8| equality(Token::Local(0), value);
    translations! {
        "Switch (Local0) {}" => (),
        "Switch (ABCD) {}" => store(path("ABCD"), LAST),
        "Switch (Local0) {Case (1) {Local1 = 1}}" => {
            Operation::If.of((equals(1), store(1_u8, Token::Local(1))))
        },
        "Switch (Local0) {Case (1) {Local1 = 1 Break} Default {Local1 = 2}}" => {
            let other = Operation::Else.of((store(2_u8, Token::Local(1)),));
            (Operation::If.of((equals(1), store(1_u8, Token::Local(1)))), other)
        },
        "Switch (Local0) {Case (1) {Local1 = 1; Break;;}}" => {
            Operation::If.of((equals(1), store(1_u8, Token::Local(1))))
        },
        "Switch (Local0) {Case (1) {} Case (2) {}}" => choice(Token::Local(0)),
        "Switch (Local0) {Case (Package () {1, 2}) {}}" => {
            Operation::If.of((Operation::LogicalOr.of((equals(1), equals(2))), ()))
        },
        "Switch (Local0) {Default {Local1 = 1}}" => {
            Operation::If.of((1_u8, store(1_u8, Token::Local(1))))
        },
        "Switch (ABCD) {Case (1) {}}" => Operation::If.of((equality(path("ABCD"), 1), ())),
        "Switch (ABCD) {Case (Package () {1}) {}}" => {
            Operation::If.of((equality(path("ABCD"), 1), ()))
        },
        "Switch (ABCD) {Case (1) {} Default {Local1 = 2}}" => {
            let other = Operation::Else.of((store(2_u8, Token::Local(1)),));
            (Operation::If.of((equality(path("ABCD"), 1), ())), other)
        },
        "Switch (ABCD) {Case (1) {} Case (2) {}}" => (store(path("ABCD"), LAST), choice(LAST)),
        "Switch (ABCD) {Case (Package () {1, 2}) {}}" => {
            let either = Operation::LogicalOr.of((equality(LAST, 1), equality(LAST, 2)));
            (store(path("ABCD"), LAST), Operation::If.of((either, ())))
        },
    }
}

#[test]
fn switches_only_turn_into_loops_when_something_leaves_them() {
    let equals = |value: u8| equality(Token::Local(0), value);
    let leave = || Operation::Break.of(());
    let guarded = || Operation::If.of((Token::Local(1), leave()));
    let last = || store(1_u8, Token::Local(2));
    translations! {
        "Switch (Local0) {Case (1) {If (Local1) {Break} Local2 = 1}}" => {
            let case = Operation::If.of((equals(1), (guarded(), last())));
            Operation::While.of((1_u8, (case, leave())))
        },
        "Switch (Local0) {Case (1) {Break Local2 = 1}}" => {
            let case = Operation::If.of((equals(1), (leave(), last())));
            Operation::While.of((1_u8, (case, leave())))
        },
        "While (Local3) {Switch (Local0) {Case (1) {If (Local1) {Break} Continue}}}" => {
            let repeat = (store(1_u8, FLAG), leave());
            let case = Operation::If.of((equals(1), (guarded(), repeat)));
            let switch = Operation::While.of((1_u8, (case, leave())));
            let next = Operation::If.of((FLAG, Operation::Continue.of(())));
            Operation::While.of((Token::Local(3), (store(0_u8, FLAG), switch, next)))
        },
    }
}

#[test]
fn methods_inside_of_statements_keep_to_themselves() {
    let next = || Operation::Continue.of(());
    let count = || Operation::Increment.of((Token::Local(1),));
    let helper = || method("HELP", 0, ());
    translations! {
        "For (, Local0, Local1++) {Method (HELP) {Continue} Continue}" => {
            let body = (method("HELP", 0, next()), (count(), next()), count());
            Operation::While.of((Token::Local(0), body))
        },
        "Switch (Local0) {Case (1) {Method (HELP) {} Break}}" => {
            Operation::If.of((equality(Token::Local(0), 1), helper()))
        },
        "Switch (Local0) {Case (1) {Method (HELP) {} If (Local1) {Break} Noop}}" => {
            let leave = || Operation::Break.of(());
            let guarded = Operation::If.of((Token::Local(1), leave()));
            let body = (helper(), guarded, Operation::NoOperation.of(()));
            let case = Operation::If.of((equality(Token::Local(0), 1), body));
            Operation::While.of((1_u8, (case, leave())))
        },
        "Method (HELP) {} Switch (ABCD) {Case (1) {} Case (2) {}}" => {
            (helper(), store(path("ABCD"), LAST), choice(LAST))
        },
        "Method (MAIN) {
            Local7 = 1 Method (HELP) {} Local6 = 1
            Switch (ABCD) {Case (1) {} Case (2) {}}
        }" => {
            let place = Token::Local(5);
            let before = (store(1_u8, LAST), helper(), store(1_u8, FLAG));
            method("MAIN", 0, (before, store(path("ABCD"), place), choice(place)))
        },
    }
}

#[test]
fn switches_choose_one_case() {
    for (subject, expected) in [
        ("0", "0x64"),
        ("1", "0xA"),
        ("2", "0x14"),
        ("3", "0x14"),
        ("4", "0x64"),
    ] {
        let body = format!(
            "Local0 = {subject}
            Local1 = 0
            Switch (Local0 + 0) {{
                Case (1) {{ Local1 += 10 Break }}
                Case (Package () {{2, 3}}) {{ If (Local0 > 1) {{ Local1 += 20 Break }} Local1 += 1000 }}
                Default {{ Local1 += 100 }}
            }}
            Return (Local1)"
        );
        assert_eq!(run(&body), expected, "{subject}");
    }
    assert_eq!(
        run(
            "Switch (\"two\") {Case (\"one\") {Return (1)} Case (\"two\") {Return (2)}} Return (3)"
        ),
        "0x2"
    );
    assert_eq!(
        run(
            "Switch (Buffer () {1, 2}) {Case (Buffer () {1}) {Return (1)} Case (Buffer () {1, 2}) {Return (2)}} Return (3)"
        ),
        "0x2"
    );
}

#[test]
fn the_subject_decides_how_values_compare() {
    runs! {
        "Switch (0x10) {Case (\"10\") {Return (1)}} Return (2)" => "0x1",
        "Switch (\"10\") {Case (0x10) {Return (1)}} Return (2)" => "0x2",
        "Switch (0x10) {Case (Package () {3, \"10\"}) {Return (1)}} Return (2)" => "0x1",
        "Switch (\"10\") {Case (Package () {3, 0x10}) {Return (1)}} Return (2)" => "0x2",
        "Local0 = Buffer () {0x31} Switch (Local0) {Case (0x31) {Return (1)}} Return (2)" => "0x2",
        "Switch (0x31) {Case (Buffer () {0x31}) {Return (1)}} Return (2)" => "0x1",
    }
}

#[test]
fn loops_and_switches_nest() {
    assert_eq!(
        run("Local1 = 0
            For (Local0 = 0, Local0 < 10, Local0++) {
                Switch (Local0 % 4) {
                    Case (0) { Continue }
                    Case (1) { If (Local0 == 9) { Break } Local1 += 1 }
                    Case (2) { If (Local0 == 2) { Continue } Local1 += 100 }
                    Default { Local1 += 1000 Break }
                }
                Local1 += 10000
            }
            Return (Local1)"),
        "0xF296"
    );
    assert_eq!(
        run("Local1 = 0
            For (Local0 = 0, Local0 < 5, Local0++) {
                Switch (Local0) { Case (2) { Continue } }
                Local1 += Local0
            }
            Return (Local1)"),
        "0x8"
    );
    assert_eq!(
        run("Local1 = 0
            Local0 = 0
            While (Local0 < 5) {
                Local0++
                Switch (Local0) {
                    Case (2) {
                        Switch (Local1) {
                            Case (1) { If (One) { Break } Local1 += 50 }
                            Default { Continue }
                        }
                        Local1 += 5
                    }
                    Case (4) { If (One) { Continue } }
                }
                Local1++
            }
            Return (Local1)"),
        "0x9"
    );
}

#[test]
fn temporaries_take_what_nobody_uses() {
    let switch = "Switch (ABCD) {Case (1) {} Case (2) {}}";
    let assignments = |first: u8| {
        let assignments = (first..8).map(|local| format!("Local{local} = 1 "));
        assignments.collect::<String>()
    };
    let stores = [0, 1, 2, 3, 4, 5, 6, 7].map(|local| store(1_u8, Token::Local(local)));
    let first = Token::Local(0);
    let place = path("_T_0");
    let copy = Operation::CopyObject.of((path("ABCD"), place));
    let content = (name("_T_0", 0_u8), copy, choice(place), &stores);
    let method = |flags: u8| Operation::Method.of((path("MAIN"), flags, &content));
    translations! {
        &format!("While (Local0) {{}} Local7 = 1 {switch}") => {
            let cycle = Operation::While.of((first, ()));
            (cycle, store(1_u8, LAST), store(path("ABCD"), FLAG), choice(FLAG))
        },
        &format!("{}{switch}", assignments(1)) => {
            (&stores[1..], store(path("ABCD"), first), choice(first))
        },
        &format!("Method (MAIN) {{{switch} {}}}", assignments(0)) => method(0x08),
        &format!("Method (MAIN, 2, Serialized, 3) {{{switch} {}}}", assignments(0)) => {
            method(0x3A)
        },
    }
}

#[test]
fn temporaries_never_collide() {
    let body =
        "Local0 = 1 Local1 = 1 Local2 = 1 Local3 = 1 Local4 = 1 Local5 = 1 Local6 = 1 Local7 = 2
        Switch (Local0 + Local7) {Case (1) {Return (1)} Case (3) {Return (Local7)}}
        Return (0)";
    assert_eq!(run(body), "0x2");
    let code = compile(&format!("Method (MAIN) {{ {body} }}"));
    assert!(code.windows(4).any(|name| name == b"_T_0"));
    let body = "Local0 = 1 Local1 = 1 Local2 = 1 Local3 = 1 Local4 = 1 Local5 = 1 Local6 = 1
        Local7 = \"x\"
        Switch (Concatenate (Local7, \"yz\")) {
            Case (\"uvw\") {Return (1)} Case (\"xyz\") {Return (2)}
        }
        Return (0)";
    assert_eq!(run(body), "0x2");
}

#[test]
fn formatted_output_is_concatenated() {
    let [a, b] = [Token::Local(0), Token::Local(1)];
    let join = |left, right| Operation::Concatenate.of((left, right, ()));
    translations! {
        "Printf (\"\")" => store("", Token::Debug),
        "Fprintf (ABCD, \"\")" => store("", path("ABCD")),
        "Printf (\"text\")" => store("text", Token::Debug),
        "Printf (\"%o\", Local0)" => store(join("", a), Token::Debug),
        "Printf (\"a%xb\", Local0)" => {
            let start = Operation::Concatenate.of(("a", a, ()));
            store(Operation::Concatenate.of((start, "b", ())), Token::Debug)
        },
        "Fprintf (ABCD, \"%s%X\", Local0, Local1)" => {
            store(Operation::Concatenate.of((join("", a), b, ())), path("ABCD"))
        },
    }
    assert_eq!(
        run("Fprintf (Local0, \"%o and %o\", 1, \"two\") Return (Local0)"),
        "\"0000000000000001 and two\""
    );
}

#[test]
fn misplaced_statements_are_refused() {
    problems! {
        "Switch (Local0) {Local1 = 1}" => MisplacedTerm,
        "Switch (Local0) {Default {} Default {}}" => MisplacedTerm,
        "Switch (Local0) {} + 1" => Expected("a term"),
        "Local1 = 2 Switch (Local0) {} + 1" => Expected("a term"),
        "Switch (Local0) {Case (1) {}} = 1" => Expected("a term"),
        "Add (Switch (ABCD) {}, 2)" => MisplacedTerm,
        "Local0 = Printf (\"text\")" => MisplacedTerm,
        "Switch (Local0) {Case (1) {}} Else {}" => MisplacedElse,
        "Switch (Local0) {Case (1) {}} ElseIf (One) {}" => MisplacedElse,
        "Switch (Local0) {Case (1) {If (Local1) {Break} Continue}}" => MisplacedBreak,
        "Printf (\"%q\", 1)" => InvalidEscape,
        "Printf (\"%\")" => InvalidEscape,
        "Printf (\"%o\")" => TooFewArguments,
        "Printf (\"text\", 1)" => TooManyArguments,
        "Fprintf (Local0, \"%o\", 1, 2)" => TooManyArguments,
        "Printf (Local0)" => Expected("a text"),
        "For (Local0 = 0, Local0 < 5, Local0++, 1) {}" => TooManyArguments,
    }
}

#[test]
fn empty_branches_stay_correct() {
    runs! {
        "Switch (1) {Default {}} Return (5)" => "0x5",
        "Switch (1) {Case (1) {Break Return (4)}} Return (5)" => "0x5",
        "Switch (1) {Case (Package () {}) {Return (4)}} Return (5)" => "0x5",
        "Switch (1) {Case (Package () {}) {} Default {Return (6)}} Return (5)" => "0x6",
        "For (Local0 = 0, Local0 < 3, Local0++) {} Return (Local0)" => "0x3",
    }
}

#[test]
fn code_outside_of_methods_has_temporaries_too() {
    let assignments = (0..8).map(|local| format!("Local{local} = {local}"));
    let assignments = assignments.collect::<Vec<_>>().join(" ");
    let mut laboratory = Laboratory::from_source(&format!(
        "Name (SEEN, 0)
        {assignments}
        Switch (Local3 + Local4) {{Case (1) {{SEEN = 1}} Case (7) {{SEEN = Local5}}}}
        Method (MAIN) {{Return (SEEN)}}"
    ));
    assert_eq!(laboratory.call("MAIN", &[]), "0x5");
    assert_eq!(laboratory.host.faults, []);
}

#[test]
fn functions_are_methods() {
    let types = |count: usize| vec!["IntObj"; count].join(", ");
    let function = |count| format!("Function (MTHD, IntObj, {{{}}}) {{}}", types(count));
    let explicit = |count| format!("Method (MTHD, , , , , {{{}}}) {{}}", types(count));
    for count in 0..8_u8 {
        let expected = assemble(method("MTHD", count, ()));
        assert_eq!(compile(&function(count.into())), expected);
        assert_eq!(compile(&explicit(count.into())), expected);
    }
    problems! {
        &function(8) => TooManyArguments,
        &explicit(8) => TooManyArguments,
    }
}
