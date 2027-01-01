// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of control flow: evaluation order, calls, loops, scopes and the recovery from broken code.

use acpi::bytecode::assembly::{Buffer, Invocation, Package, Term};
use acpi::bytecode::length::PackageLength;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::{Argument, Debug, Local};
use acpi::foundation::error::Error;
use acpi::language::document::program::Program;
use acpi::machine::host::Host;
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::machine::state::{Limits, Machine};

use crate::machine::host::Simulator;
use crate::{
    Chaos, Laboratory, assemble, block, climb, compile, describe, encode, evaluate, give, invoke,
    locate, method, name, path, price_of, run_with, runs, seal, store, used_memory, write,
};

#[test]
fn methods_return_their_values() {
    assert_eq!(evaluate(Operation::Return.of((42_u64,))), "0x2A");
}

#[test]
fn methods_without_a_return_give_their_last_value() {
    let terms = "Name (NUMB, 5)
        Name (TEXT, \"abc\")
        Method (NADA) {}
        Method (FOUR) {Return (4)}
        Method (SEVE) {Local0 = 7}
        Method (HOPE, 1) {Local0 = Arg0 FOUR ()}";
    let run = |body: &str| run_with(terms, body);
    for (body, expected) in [
        ("", "0x0"),
        ("NADA ()", "0x0"),
        ("Local0 = 7", "0x7"),
        ("TEXT = \"def\"", "\"def\""),
        ("Local0 = TEXT Local0 [0] = 0x78", "0x78"),
        ("Local0 = 7 Sleep (1)", "0x7"),
        ("Local0 = 7 Notify (\\_SB, 1)", "0x7"),
        ("Local0 = 7 Name (THIN, 3)", "0x7"),
        ("Local0 = 7 Sleep (FOUR ())", "0x7"),
        ("FOUR () Stall (SEVE ())", "0x4"),
        ("FOUR ()", "0x4"),
        ("SEVE ()", "0x7"),
        ("HOPE (9)", "0x4"),
        ("Local0 = 7 If (0) {Local0 = 8}", "0x0"),
        ("Local0 = 7 If (3) {}", "0x3"),
        ("If (1) {Local0 = 8}", "0x8"),
        ("If (0) {Local0 = 8} Else {Local0 = 9}", "0x9"),
        ("Local0 = 3 While (Local0) {Local0--}", "0x0"),
        ("While (1) {Local0 = 8 Break}", "0x8"),
        ("NUMB++", "0x6"),
        ("Local0 = 7 Return ()", "0x0"),
        ("Return (NADA () + 1)", "0x1"),
        ("Return (SEVE () + FOUR ())", "0xB"),
    ] {
        assert_eq!(run(body), expected, "{body}");
    }
    assert_eq!(evaluate(path("\\_REV")), "0x2");
}

#[test]
fn unset_variables_are_reported_once() {
    let run = |body: &str| {
        let mut laboratory = Laboratory::from_source(&format!(
            "Name (NUMB, 5)
            Method (NEXT, 1) {{Return (Arg0 + 1)}}
            Method (DEEP, 1) {{Arg0++ Return (Arg0)}}
            Method (MAIN) {{{body}}}"
        ));
        let outcome = laboratory.call("MAIN", &[]);
        let faults = &laboratory.host.faults;
        assert!(
            faults
                .iter()
                .all(|fault| fault.error == Error::UninitializedValue)
        );
        (outcome, faults.len())
    };
    for (body, expected, faults) in [
        ("Return (Local0)", "0x0", 1),
        ("Return (Local0 + Local0)", "0x0", 1),
        ("Return (Local0 + Local1)", "0x0", 2),
        ("Local0 = Local0 Return (Local0)", "0x0", 1),
        ("NUMB = Local3 Return (NUMB)", "0x0", 1),
        ("Local0++ Return (Local0)", "0x1", 1),
        ("Local0-- Return (Local0)", "0xFFFFFFFFFFFFFFFF", 1),
        ("If (Local0) {Return (1)} Return (Local0)", "0x0", 1),
        ("While (Local0 < 3) {Local0++} Return (Local0)", "0x3", 1),
        ("Return (NEXT (Local0))", "0x1", 1),
        ("Return (Arg2)", "0x0", 1),
        ("Arg2++ Return (Arg2)", "0x1", 1),
        ("Return (ObjectType (Local0))", "0x0", 0),
        (
            "Return (Concatenate (Local0, Arg0))",
            "\"[Uninitialized Object][Uninitialized Object]\"",
            0,
        ),
        ("Local0 = 7 Return (Local0)", "0x7", 0),
        ("Return (DEEP (Local0) + Local0)", "0x1", 1),
        ("CopyObject (Local0, Local1) Return (Local1)", "0x0", 1),
    ] {
        assert_eq!(run(body), (expected.to_owned(), faults), "{body}");
    }
}

#[test]
fn reports_of_unset_variables_name_their_place() {
    let body = (store(1_u64, Local(1)), store(Local(3), Local(1)));
    let code = assemble(method("MAIN", 0, body));
    let mut laboratory = Laboratory::from_code(2, &code);
    let (mut machine, host) = laboratory.boot();
    machine.call(host, Node::ROOT, "MAIN", &[]).unwrap();
    let [fault] = &host.faults[..] else {
        panic!("one report is expected")
    };
    let place = code.iter().position(|byte| *byte == 0x63).unwrap();
    assert_eq!(fault.offset, 36 + place);
    assert_eq!(fault.method, Some(locate(&machine, "MAIN")));
    assert_eq!(machine.fault(), None);
}

#[test]
fn nested_expressions_evaluate_inside_out() {
    let sum = Operation::Add.of((
        Operation::Multiply.of((6_u64, 7_u64)),
        Operation::Subtract.of((10_u64, 3_u64)),
    ));
    assert_eq!(evaluate(Operation::Return.of((sum,))), "0x31");
}

#[test]
fn operands_keep_the_value_they_had_when_they_were_evaluated() {
    let terms = "
        Name (NUMB, 1)
        Name (TEXT, \"old\")
        Name (PACK, Package () {1, 2})
        OperationRegion (REGI, SystemMemory, 0x100, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {UNIT, 8}
        Method (MOVE) {NUMB = 0x10 UNIT = 0x20 TEXT = \"new\" Return (0x100)}
        Method (JOIN, 3) {Return ((Arg0 << 8) | Arg2)}
        Method (GIVE, 1) {MOVE () Return (Arg0)}";
    for (body, expected) in [
        ("Return (NUMB + MOVE ())", "0x101"),
        ("Return (MOVE () + NUMB)", "0x110"),
        ("UNIT = 2 Return (UNIT + MOVE ())", "0x102"),
        ("Return (JOIN (NUMB, MOVE (), NUMB))", "0x110"),
        ("Local0 = 1 Return (Local0 + Local0++)", "0x3"),
        ("Local0 = 1 Return (Local0++ + Local0)", "0x4"),
        ("Local0 = 5 Return ((Local0 = 7) + Local0)", "0xE"),
        ("Return (GIVE (NUMB))", "0x1"),
        ("Return (GIVE (TEXT))", "\"old\""),
        ("TEXT = \"older\" Return (GIVE (TEXT))", "\"older\""),
        ("Return (Concatenate (TEXT, GIVE (TEXT)))", "\"oldold\""),
        ("GIVE (0) Return (TEXT)", "\"new\""),
        (
            "Return (Concatenate (TEXT, ToHexString (MOVE ())))",
            "\"old0x100\"",
        ),
        (
            "Local0 = Package (3) {NUMB + 0, MOVE () + 0, NUMB + 0} Return (Local0)",
            "Package[0x1, 0x100, 0x10]",
        ),
        (
            "Local0 = 0 PACK[Local0] = Local0++ Return (PACK)",
            "Package[0x1, 0x1]",
        ),
        ("NUMB = 5 If (NUMB && MOVE ()) {Return (NUMB)}", "0x10"),
    ] {
        assert_eq!(run_with(terms, body), expected, "{body}");
    }
}

#[test]
fn loops_run_until_their_predicate_fails() {
    let body = (
        Operation::Store.of((0_u64, Local(0))),
        Operation::Store.of((0_u64, Local(1))),
        Operation::While.of((
            Operation::LogicalLess.of((Local(0), 1000_u64)),
            (
                Operation::Increment.of((Local(0),)),
                Operation::Add.of((Local(1), Local(0), Local(1))),
            ),
        )),
        Operation::Return.of((Local(1),)),
    );
    assert_eq!(evaluate(body), format!("{:#X}", 500_500));
}

#[test]
fn arguments_reach_methods() {
    let terms = (
        method(
            "SUMM",
            2,
            Operation::Return.of((Operation::Add.of((Argument(0), Argument(1))),)),
        ),
        method(
            "MAIN",
            1,
            Operation::Return.of((Invocation {
                method: path("SUMM"),
                arguments: (Argument(0), 5_u64),
            },)),
        ),
    );
    assert_eq!(
        Laboratory::new(terms).call("MAIN", &[Object::Integer(37)]),
        "0x2A"
    );
}

#[test]
fn loops_can_be_left_and_continued() {
    let body = (
        store(0_u64, Local(0)),
        store(0_u64, Local(1)),
        Operation::While.of((
            1_u64,
            (
                Operation::Increment.of((Local(0),)),
                Operation::If.of((
                    Operation::LogicalGreater.of((Local(0), 10_u64)),
                    Operation::If.of((1_u64, Operation::Break.of(()))),
                )),
                Operation::If.of((
                    Operation::And.of((Local(0), 1_u64)),
                    Operation::Continue.of(()),
                )),
                Operation::Add.of((Local(1), Local(0), Local(1))),
            ),
        )),
        give(Local(1)),
    );
    assert_eq!(evaluate(body), "0x1E");
}

#[test]
fn nested_loops_break_one_level() {
    let body = (
        store(0_u64, Local(0)),
        store(0_u64, Local(2)),
        Operation::While.of((
            Operation::LogicalLess.of((Local(0), 3_u64)),
            (
                Operation::Increment.of((Local(0),)),
                Operation::While.of((
                    1_u64,
                    (
                        Operation::Increment.of((Local(2),)),
                        Operation::Break.of(()),
                    ),
                )),
            ),
        )),
        give(Local(2)),
    );
    assert_eq!(evaluate(body), "0x3");
}

#[test]
fn conditions_choose_their_branch() {
    let choose = |value: u64| {
        evaluate((
            Operation::If.of((Operation::LogicalEqual.of((value, 1_u64)), give("one"))),
            Operation::Else.of(((
                Operation::If.of((Operation::LogicalEqual.of((value, 2_u64)), give("two"))),
                Operation::Else.of((give("many"),)),
            ),)),
        ))
    };
    assert_eq!(
        [choose(1), choose(2), choose(3)],
        ["\"one\"", "\"two\"", "\"many\""]
    );
    assert_eq!(
        evaluate(Operation::Else.of((give(1_u64),))),
        "InvalidInstruction"
    );
    assert_eq!(evaluate(Operation::Break.of(())), "InvalidInstruction");
    assert_eq!(evaluate(Operation::Continue.of(())), "InvalidInstruction");
}

#[test]
fn returns_leave_every_block() {
    let body = Operation::While.of((
        1_u64,
        Operation::If.of((1_u64, Operation::While.of((1_u64, give(8_u64))))),
    ));
    assert_eq!(evaluate((body, give(9_u64))), "0x8");
}

#[test]
fn methods_run_in_their_own_scope() {
    let terms = (
        Operation::Device.of((
            "DEV0",
            (
                name("NUMB", 1_u64),
                method("GETN", 0, give(path("NUMB"))),
                method(
                    "MAKE",
                    0,
                    (method("INNE", 0, give(5_u64)), give(invoke("INNE", ()))),
                ),
            ),
        )),
        name("NUMB", 2_u64),
        method("MAIN", 0, give(invoke("\\DEV0.GETN", ()))),
    );
    let mut laboratory = Laboratory::new(terms);
    assert_eq!(laboratory.call("MAIN", &[]), "0x1");
    assert_eq!(laboratory.call("DEV0.MAKE", &[]), "0x5");
}

#[test]
fn locals_belong_to_one_invocation() {
    let terms = (
        method(
            "SETS",
            0,
            (store(9_u64, Local(0)), store(9_u64, Argument(0))),
        ),
        method(
            "MAIN",
            1,
            (
                store(1_u64, Local(0)),
                invoke("SETS", ()),
                give(Operation::Add.of((Local(0), Argument(0)))),
            ),
        ),
    );
    assert_eq!(Laboratory::new(terms).call("MAIN", &[2.into()]), "0x3");
}

fn attack(tables: &[Vec<u8>], seed: u64) {
    let mut memory = used_memory(1 << 16);
    let mut machine = Machine::new(&mut memory).unwrap();
    machine.set_limits(Limits {
        operations: 20_000,
        ..Limits::default()
    });
    let mut host = Simulator::default();
    for table in tables {
        let _ = machine.load(&mut host, table);
    }
    machine.initialize(&mut host).unwrap_or_default();
    let nodes: Vec<_> = machine.descendants(Node::ROOT).collect();
    let arguments = [
        Object::Integer(seed),
        Object::from("text"),
        Object::from(&[1_u8, 2, 3][..]),
    ];
    for node in nodes {
        let path = machine.path(node).to_string();
        assert!(path == "?" || path.len() < 1280);
        if let Ok(object) = machine.evaluate(&mut host, node, &arguments) {
            assert!(format!("{object:?}").len() < 1 << 22);
        }
    }
    assert_ne!(machine.run(&mut host), Some(0));
    let definitions: Vec<_> = machine.definitions().collect();
    for definition in definitions {
        machine.unload(&mut host, definition).unwrap();
    }
    machine.compact();
    let healthy = seal(*b"SSDT", 2, &assemble(method("\\OKAY", 0, give(1_u64))));
    machine
        .remove(machine.find(Node::ROOT, "\\OKAY").unwrap_or(Node::ROOT))
        .unwrap_or_default();
    machine.load(&mut host, &healthy).unwrap();
    machine.set_limits(Limits::default());
    assert_eq!(
        machine
            .call(&mut host, Node::ROOT, "\\OKAY", &[])
            .unwrap()
            .integer(),
        Ok(1)
    );
    host.breakpoint();
}

#[test]
fn structured_chaos_cannot_break_the_machine() {
    for seed in 0..1500 {
        let mut chaos = Chaos::new(seed);
        let first = seal(*b"DSDT", 2, &chaos.code(60));
        let mut body = vec![0x14];
        let inner = chaos.code(40);
        body.extend(encode(&PackageLength::enclosing(inner.len() + 5).unwrap()));
        body.extend(b"MAIN\x03");
        body.extend(inner);
        attack(&[first, seal(*b"SSDT", 1, &body)], seed);
    }
}

#[test]
fn noise_cannot_break_the_machine() {
    for seed in 0..3000 {
        let mut chaos = Chaos::new(seed);
        let length = chaos.randomness.below(200);
        let code: Vec<_> = (0..length).map(|_| chaos.randomness.byte()).collect();
        attack(&[seal(*b"DSDT", 2, &code)], seed);
    }
}

#[test]
fn damaged_code_cannot_break_the_machine() {
    for seed in 0..1500 {
        let mut chaos = Chaos::new(seed);
        let mut code = chaos.code(50);
        for _ in 0..=chaos.randomness.below(4) {
            let position = chaos.randomness.below(code.len());
            match chaos.randomness.below(3) {
                0 => code[position] = chaos.randomness.byte(),
                1 => code.truncate(position.max(1)),
                _ => drop(code.remove(position)),
            }
            if code.is_empty() {
                code.push(0);
            }
        }
        attack(&[seal(*b"DSDT", 2, &code)], seed);
    }
}

#[test]
fn values_without_statements_are_discarded() {
    let body = (
        Operation::Add.of((1_u64, 2_u64)),
        5_u64,
        store(Package((Buffer(&[1]),)), Debug),
        give(1_u64),
    );
    assert_eq!(evaluate(body), "0x1");
    assert_eq!(
        evaluate(Operation::Divide.of((1_u64, 0_u64))),
        format!("{:?}", Error::DivisionByZero)
    );
}

#[test]
fn the_language_has_a_revision() {
    runs! {
        "Return (Revision)" => "0x2",
        "Return (Revision + 1)" => "0x3",
        "Local0 = Revision Return (Local0)" => "0x2",
    }
}

#[test]
fn references_are_read_where_a_value_is_needed() {
    let terms = "Name (NUMB, 5)
        Name (TEXT, \"12\")
        Name (PACK, Package () {1, 2, NUMB})
        Name (DATA, Buffer () {7, 8})
        Name (LINK, 0)
        CreateByteField (DATA, 1, PART)
        OperationRegion (REGI, SystemMemory, 0x1000, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 8}
        Method (NEXT, 1) {Return (Arg0 + 1)}
        Method (SELF, 1) {Return (Arg0)}";
    let deep = "Local0 = RefOf (NUMB) Local1 = RefOf (Local0) Local2 = RefOf (Local1)";
    for (body, expected) in [
        ("Return (RefOf (NUMB) + 1)", "0x6"),
        ("Return (1 + RefOf (NUMB))", "0x6"),
        ("Return (PACK [1] + 1)", "0x3"),
        ("Return (PACK [2] + 1)", "0x6"),
        ("Return (DATA [1] + 1)", "0x9"),
        ("Return (TEXT [0] + 1)", "0x32"),
        ("Return (RefOf (PART) + 1)", "0x9"),
        ("FLD0 = 4 Return (RefOf (FLD0) + 1)", "0x5"),
        ("Return (Concatenate (RefOf (TEXT), \"3\"))", "\"123\""),
        ("Return (RefOf (NUMB) == 5)", "0xFFFFFFFFFFFFFFFF"),
        ("Return (RefOf (TEXT) == \"12\")", "0xFFFFFFFFFFFFFFFF"),
        ("NUMB = 0 If (RefOf (NUMB)) {Return (1)} Return (2)", "0x2"),
        ("Return (ToHexString (RefOf (DATA)))", "\"0x07,0x08\""),
        ("Return (Mid (RefOf (TEXT), 1, 1))", "\"2\""),
        ("Return (Match (RefOf (PACK), MEQ, 2, MTR, 0, 0))", "0x1"),
        ("Return (NEXT (RefOf (NUMB)))", "0x6"),
        ("CopyObject (RefOf (NUMB), LINK) Return (LINK + 1)", "0x6"),
        (
            "Return (Buffer (RefOf (NUMB)) {})",
            "Buffer([00, 00, 00, 00, 00])",
        ),
        ("Return (SELF (RefOf (Local0)))", "Reference(Uninitialized)"),
        ("Return (PACK [1])", "Reference(0x2)"),
        ("Return (Package () {PACK [1]})", "Package[Reference(0x2)]"),
        ("Return (RefOf (Local0) + 1)", "UninitializedValue"),
        ("Return (RefOf (REGI) + 1)", "UnexpectedType"),
        ("Return (Debug + 1)", "UnexpectedType"),
    ] {
        assert_eq!(run_with(terms, body), expected, "{body}");
    }
    assert_eq!(
        run_with(terms, &format!("{deep} Return (Local2 + 1)")),
        "0x6"
    );
}

#[test]
fn blocks_may_end_early() {
    let mut laboratory = Laboratory::from_code(
        2,
        &assemble((
            name("AAAA", 1_u64),
            Operation::If.of((1_u64, give(5_u64))),
            name("BBBB", 2_u64),
        )),
    );
    let (mut machine, host) = laboratory.boot();
    assert!(machine.find(Node::ROOT, "AAAA").is_ok());
    assert_eq!(machine.find(Node::ROOT, "BBBB"), Err(Error::UndefinedName));
    assert_eq!(host.faults, []);
    let again = seal(*b"SSDT", 2, &assemble((give(1_u64), name("CCCC", 3_u64))));
    machine.load(host, &again).unwrap();
    assert_eq!(machine.find(Node::ROOT, "CCCC"), Err(Error::UndefinedName));
    assert_eq!(machine.definitions().count(), 2);
}

#[test]
fn objects_without_a_value_cannot_be_read() {
    let mut laboratory = Laboratory::from_source(
        "External (VOID)
        Name (PACK, Package () {VOID})
        Method (READ) {Return (VOID)}
        Method (LOOK) {Return (DerefOf (PACK [0]))}
        Method (KIND) {Return (ObjectType (VOID))}",
    );
    let (mut machine, host) = laboratory.boot();
    machine
        .define(Node::ROOT, "VOID", &Object::Uninitialized)
        .unwrap();
    let mut call = |path| describe(machine.call(host, Node::ROOT, path, &[]));
    assert_eq!(call("READ"), "UninitializedValue");
    assert_eq!(call("LOOK"), "UninitializedValue");
    assert_eq!(call("KIND"), "0x0");
}

#[test]
fn devices_travel_through_packages() {
    let terms = "Device (DEV0) {Name (NUMB, 6)}
        Name (PACK, Package (2) {})
        Method (MAIN) {
            PACK [0] = DEV0
            CopyObject (DEV0, PACK [1])
            Local0 = DerefOf (PACK [0])
            Notify (Local0, 1)
            Notify (DerefOf (PACK [1]), 2)
            Return (ObjectType (PACK [0]))
        }";
    let mut laboratory = Laboratory::from_source(terms);
    assert_eq!(laboratory.call("MAIN", &[]), "0x6");
    assert_eq!(laboratory.host.notifications.len(), 2);
}

#[test]
fn spawned_methods_outlive_their_table() {
    let mut laboratory = Laboratory::from_source("");
    let (mut machine, host) = laboratory.boot();
    let table = seal(*b"SSDT", 2, &compile("Method (MINE) {Return (5)}"));
    let definition = machine.load(host, &table).unwrap();
    let node = machine.find(Node::ROOT, "MINE").unwrap();
    let task = machine.spawn(node, &[]).unwrap();
    machine.unload(host, definition).unwrap();
    machine.compact();
    assert_eq!(machine.spawn(node, &[]), Err(Error::StaleHandle));
    machine.run(host);
    assert_eq!(machine.outcome(task), Ok(Some(Object::Integer(5))));
}

fn execute(code: &[u8]) -> String {
    let mut terms = vec![0x14];
    terms.extend(encode(&PackageLength::enclosing(code.len() + 5).unwrap()));
    terms.extend(b"MAIN\0");
    terms.extend(code);
    Laboratory::from_code(2, &terms).call("MAIN", &[])
}

#[test]
fn values_are_not_places() {
    let reference = [0xA4, 0x71, 0x72, 0x01, 0x0A, 0x02, 0x00];
    assert_eq!(execute(&reference), "UnexpectedType");
    let target = [0x70, 0x01, 0x72, 0x01, 0x0A, 0x02, 0x00];
    assert_eq!(execute(&target), "UnexpectedType");
}

#[test]
fn statements_end_inside_their_block() {
    let alternative = [0xA0, 0x02, 0x00, 0xA1, 0x02, 0x0B, 0x34, 0x12, 0xA4, 0x01];
    assert_eq!(execute(&alternative), "UnexpectedEnd { position: 49 }");
    let condition = [0xA0, 0x03, 0x01, 0x0B, 0x34, 0x12, 0xA4, 0x01];
    assert_eq!(execute(&condition), "UnexpectedEnd { position: 47 }");
}

#[test]
fn empty_elements_have_no_value() {
    let read = |body| run_with("Name (PACK, Package (2) {7})", body);
    assert_eq!(read("Return (DerefOf (PACK [0]))"), "0x7");
    assert_eq!(read("Return (DerefOf (PACK [1]))"), "UninitializedValue");
    assert_eq!(
        read("Local0 = PACK [1] Return (DerefOf (Local0))"),
        "UninitializedValue"
    );
}

#[test]
fn skipped_statements_do_nothing() {
    let mut laboratory = Laboratory::from_source(
        "External (GONE)
        External (LOST)
        Name (NUMB, 1)
        OperationRegion (REGI, SystemIO, 0x80, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 8}
        Method (CALL, 2) {Debug = \"called\"}
        NUMB = GONE + FLD0
        NUMB = GONE + Local0
        LOST = GONE
        CALL (GONE, CALL (1, 2))
        If (GONE) {Name (BAD0, 1)} Else {Name (BAD1, 1)}
        If (GONE) {Name (BAD2, 1)}
        While (GONE) {Name (BAD3, 1)}
        Name (GOOD, 1)",
    );
    laboratory.host.is_recording = true;
    let (machine, host) = laboratory.boot();
    let errors: Vec<_> = host.faults.iter().map(|fault| fault.error).collect();
    assert_eq!(errors, [Error::UndefinedName; 7]);
    assert_eq!(host.journal.len(), 1);
    assert!(host.journal[0].starts_with("loaded"));
    assert!(machine.find(Node::ROOT, "GOOD").is_ok());
    for name in ["BAD0", "BAD1", "BAD2", "BAD3"] {
        assert!(machine.find(Node::ROOT, name).is_err(), "{name}");
    }
}

#[test]
fn results_of_finished_tasks_need_no_memory() {
    let mut laboratory = Laboratory::from_source("Method (GIVE) {Return (Buffer (0x6000) {})}");
    laboratory.memory = used_memory(0xA000);
    let (mut machine, host) = laboratory.boot();
    for _ in 0..3 {
        let answer = machine.call(host, Node::ROOT, "GIVE", &[]).unwrap();
        assert_eq!(answer.buffer().map(<[u8]>::len), Ok(0x6000));
    }
}

#[test]
fn loops_leave_the_scopes_they_opened() {
    let mut laboratory = Laboratory::from_source(
        "Device (DEV0) {}
        While (One) {Scope (\\DEV0) {Break}}
        Name (NEXT, 1)
        Name (NUMB, 3)
        While (NUMB--) {Scope (\\DEV0) {Continue}}
        Name (LAST, 1)",
    );
    let (machine, host) = laboratory.boot();
    assert_eq!(host.faults, []);
    for name in ["\\NEXT", "\\LAST"] {
        assert!(machine.find(Node::ROOT, name).is_ok(), "{name}");
    }
    assert_eq!(machine.children(locate(&machine, "DEV0")).count(), 0);
}

#[test]
fn calls_that_never_started_leave_no_trace() {
    let mut laboratory = Laboratory::from_source(
        "External (GONE)
        Device (DEV0) {}
        Device (DEV1) {}
        Method (WORK, 1) {}
        Scope (\\DEV0) {WORK (1)}
        Scope (\\DEV1) {
            WORK (GONE)
            Name (NEXT, 1)
        }",
    );
    let (machine, host) = laboratory.boot();
    assert_eq!(host.faults.len(), 1);
    assert!(machine.find(Node::ROOT, "\\DEV1.NEXT").is_ok());
}

#[test]
fn arguments_may_replace_the_method_they_are_meant_for() {
    let terms = "Name (NUMB, 5)
        Method (OTHR, 2) {Return (Arg0 + Arg1)}
        Method (DROP) {CopyObject (NUMB, METH) Return (1)}
        Method (SWAP) {CopyObject (DerefOf (RefOf (OTHR)), METH) Return (1)}
        Method (METH, 1) {Return (Arg0 + 7)}";
    assert_eq!(run_with(terms, "Return (METH (1))"), "0x8");
    assert_eq!(run_with(terms, "Return (METH (DROP ()))"), "StaleHandle");
    assert_eq!(run_with(terms, "Return (METH (SWAP ()))"), "0x1");
}

#[test]
fn tables_may_start_with_nonsense() {
    let mut laboratory = Laboratory::from_code(2, &[0x02, 0x08]);
    let (mut machine, host) = laboratory.boot();
    assert_eq!(machine.definitions().count(), 1);
    assert_eq!(host.faults.len(), 1);
    assert_eq!(host.faults[0].offset, 36);
    let definition = machine.definitions().next().unwrap();
    assert_eq!(machine.unload(host, definition), Ok(()));
    let table = seal(*b"SSDT", 2, &[0x02, 0x08, 0xA4, 0x01]);
    let mut laboratory = Laboratory::from_source(&format!(
        "Name (HAND, 0)
        Name (DATA, Buffer () {{{}}})
        Method (MAIN) {{Load (DATA, HAND) Return (ObjectType (HAND))}}",
        table
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    ));
    assert_eq!(laboratory.call("MAIN", &[]), "0xF");
    let faults = laboratory.host.faults.iter();
    let faults: Vec<_> = faults.map(|fault| (fault.error, fault.offset)).collect();
    assert_eq!(faults, [(Error::InvalidStructure { position: 36 }, 36)]);
}

#[test]
fn an_alternative_belongs_to_a_condition() {
    let stray = || Operation::Else.of((Operation::Increment.of(("COUN",)),));
    let failure = || Operation::Divide.of((1_u64, 0_u64, (), ()));
    let faults = |statement: &dyn Term| {
        let terms = (
            name("COUN", 0_u64),
            statement,
            stray(),
            Operation::Increment.of(("COUN",)),
        );
        let mut laboratory = Laboratory::new(terms);
        let (machine, host) = laboratory.boot();
        let count = machine.object(locate(&machine, "COUN")).unwrap().integer();
        let errors: Vec<_> = host.faults.iter().map(|fault| fault.error).collect();
        (count.unwrap(), errors)
    };
    let (division, stray) = (Error::DivisionByZero, Error::InvalidInstruction);
    let condition = Operation::If.of((failure(), ()));
    assert_eq!(faults(&condition), (1, vec![division]));
    let repetition = Operation::While.of((failure(), ()));
    assert_eq!(faults(&repetition), (1, vec![division, stray]));
    let nothing = Operation::NoOperation.of(());
    assert_eq!(faults(&nothing), (1, vec![stray]));
}

#[test]
fn names_cost_their_search() {
    for (near, far) in [
        ("Local0 = Local1", "Local0 = ABCD"),
        ("Local0 = 5", "ABCD = 5"),
        ("Local0 = RefOf (Local1)", "Local0 = RefOf (ABCD)"),
    ] {
        assert!(climb(far) > climb(near) + 200, "{far}");
    }
    let declare = "Name (PACK, Package () {LATE}) Name (\\LATE, 5)";
    let read = climb(&format!("{declare} Local0 = DerefOf (PACK [0])"));
    assert!(read > climb(declare) + 200);
    let load = |path: &str| {
        let code = compile(&format!("{path}ABCD = 1 Name (LAST, 1)"));
        let table = seal(*b"SSDT", 2, &code);
        price_of("", |machine, host| {
            let _ = machine.load(host, &table);
        })
    };
    let difference = load(&"^".repeat(16_000)) - load("^");
    assert!((2990..3010).contains(&difference), "{difference}");
}

fn assert_failing_place(terms: &str) {
    const OBJECTS: &str = "Device (DEV0) {}
        Name (NUMB, 5)
        Name (BUFF, Buffer (4) {})
        Mutex (MTX0, 0)
        Mutex (MTX5, 5)
        Event (EVNT)
        OperationRegion (REGI, SystemIO, 0x100, 2)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 8, FLD1, 8, Offset (4), FAR0, 8}
        Method (FAIL, 1) {Return (NUMB)}
        External (GONE)";
    let marked = block(&format!("{OBJECTS}\n{terms}"));
    let place = marked.find('¦').unwrap();
    let source = marked.replace('¦', "");
    let mut memory = used_memory(1 << 20);
    let program = Program::parse(&source, &(), &mut memory).unwrap();
    let mut laboratory = Laboratory::from_source("");
    laboratory.tables = vec![write(&program)];
    let (mut machine, host) = laboratory.boot();
    if let Ok(method) = machine.find(Node::ROOT, "MAIN") {
        let _outcome = machine.evaluate(host, method, &[]);
    }
    let [fault] = host.faults[..] else {
        panic!("{terms}: {:?}", host.faults);
    };
    let mut locations = program.blocks().next().unwrap().locations();
    let location = locations.find(|location| location.encoded == fault.offset);
    let found = location.map_or(0, |location| location.source);
    assert_eq!(found, place, "{terms}: {}", &source[found..]);
}

#[test]
fn faults_lie_where_the_failing_term_begins() {
    let bodies = "Local0 = 5 Debug = 1 + ¦GONE
        Store (1, ¦GONE)
        Local0 = ¦Divide (1, 0)
        Debug = 1 + (2 ¦/ 0)
        Debug = 1 + (DEV0 ¦+ 2) * 3
        Local0 = 1 + FAIL (¦GONE)
        FAIL (1 ¦/ 0)
        Add (1, 2, ¦FAIL (1))
        Local0 = Package () {1, 2, 3 ¦/ 0}
        Local0 = ¦Buffer (DEV0) {}
        Local0 = ¦Package (DEV0) {1}
        ¦If (DEV0) {Local0 = 1}
        If (NUMB) {Local0 = 1 ¦/ 0}
        If (0) {} Else {Local0 = 1 ¦/ 0}
        ¦While (DEV0) {Local0 = 1}
        While (1) {Local0 = 1 Local0 = 1 ¦/ 0}
        FAR0 ¦= 1
        ¦Store (1, FAR0)
        Local0 = 1 + ¦FAR0
        ¦Add (1, 2, FAR0)
        ¦Divide (10, 3, FAR0, Local0)
        ¦Divide (10, 3, Local0, FAR0)
        ¦Increment (FAR0)
        ¦Release (MTX0)
        Acquire (MTX5, 0xFFFF) ¦Acquire (MTX0, 0xFFFF)
        ¦Wait (EVNT, 0xFFFF)
        ¦Sleep (DEV0)
        ¦Stall (101)
        ¦Stall (300)
        ¦Notify (NUMB, 1)
        Return (¦GONE)
        ¦Load (NUMB)
        Local0 = ¦LoadTable (\"LONGER\", \"\", \"\")
        Local0 = ¦ToInteger (\"12x\")
        Store (¦ToInteger (\"12x\"), FLD0)
        ¦ToInteger (\"12x\", FLD0)
        ¦CopyObject (1, MTX0)
        Return (¦CopyObject (1, MTX0))
        Return (¦LoadTable (\"LONGER\", \"\", \"\"))
        Return (¦Load (BUFF))
        Local1 = 1 + ¦Local0
        ¦Increment (Local0)
        ¦CreateField (BUFF, 0, 0, FLD2)
        ¦CreateByteField (BUFF, 4, FLD2)
        Local0 = ¦Index (BUFF, 4)
        Local0 = ¦DerefOf (\"GONE\")
        Name (NEWS, 1) ¦Name (NEWS, 1)
        Method (NEWS) {Return (1 ¦/ 0)} Local0 = 1 + NEWS ()
        Method (NEWS, 0, Serialized, 3) {} Acquire (MTX5, 0xFFFF) Local0 = 1 + ¦NEWS ()";
    for body in bodies.lines() {
        assert_failing_place(&format!("Method (MAIN) {{{body}}}"));
    }
    let tables = "¦Name (NUMB, 1)
        ¦Device (NUMB) {}
        ¦Method (NUMB) {}
        ¦OperationRegion (NUMB, SystemIO, 0, 1)
        ¦Scope (GONE) {}
        ¦Field (NUMB, ByteAcc, NoLock, Preserve) {}
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD2, 8, ¦FLD0, 8, FLD3, 8}
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD2, 8, ¦Connection (NUMB), FLD3, 8}
        Name (NEWS, Package () {1, 2 ¦/ 0})
        Device (DEV1) {Local0 = 1 ¦/ 0}
        Method (NEWS) {Return (1 ¦/ 0)} Local0 = 1 + NEWS ()
        If (1 ¦/ 0) {}";
    tables.lines().for_each(assert_failing_place);
}
