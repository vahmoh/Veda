// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the garbage collector: endless allocation in little memory, and what stays alive.

use acpi::bytecode::assembly::{Buffer, Package, Term};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::{Argument, Local};
use acpi::foundation::error::Error;
use acpi::foundation::platform::Platform;
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::machine::state::Machine;

use crate::{
    Laboratory, assemble, child_names, compile, describe, give, invoke, locate, method, name, path,
    price, price_of, run_scorched, scorch, seal, store, used_memory,
};

fn count_to(limit: u64, body: impl Term) -> impl Term {
    (
        store(0_u64, Local(7)),
        Operation::While.of((
            Operation::LogicalLess.of((Local(7), limit)),
            (body, Operation::Increment.of((Local(7),))),
        )),
    )
}

fn small(terms: impl Term, size: usize) -> Laboratory {
    let mut laboratory = Laboratory::new(terms);
    laboratory.memory = used_memory(size);
    laboratory
}

#[test]
fn garbage_never_accumulates() {
    let body = (
        count_to(
            5000,
            store(
                Operation::Concatenate
                    .of(("a string of some length", Operation::Buffer.of((64_u64,)))),
                Local(0),
            ),
        ),
        give(Operation::SizeOf.of((Local(0),))),
    );
    let mut laboratory = small(method("MAIN", 0, body), 8192);
    assert_eq!(
        laboratory.call("MAIN", &[]),
        format!("{:#X}", 23 + 64 * 3 - 1)
    );
}

#[test]
fn temporary_nodes_are_recycled() {
    let terms = (
        method(
            "MAKE",
            1,
            (
                name("TEM0", Argument(0)),
                name("TEM1", 2_u64),
                give(Operation::Add.of((path("TEM0"), path("TEM1")))),
            ),
        ),
        method(
            "MAIN",
            0,
            (
                count_to(2000, store(invoke("MAKE", (Local(7),)), Local(0))),
                give(Local(0)),
            ),
        ),
    );
    let mut laboratory = small(terms, 8192);
    assert_eq!(laboratory.call("MAIN", &[]), format!("{:#X}", 2001));
}

#[test]
fn everything_reachable_survives() {
    let body = (
        name(
            "KEEP",
            Package((Buffer(&[1, 2, 3]), Package(("deep", 5_u64)), "text")),
        ),
        store(
            Operation::ReferenceOf.of((Operation::Index.of((path("KEEP"), 1_u64)),)),
            Local(1),
        ),
        store(Buffer(&[9, 8, 7]), Local(2)),
        store(Operation::ReferenceOf.of((Local(2),)), Local(3)),
        count_to(3000, store(Operation::Buffer.of((100_u64,)), Local(0))),
        give(
            Operation::Concatenate.of((
                Operation::Dereference
                    .of((Operation::Index.of((Operation::Dereference.of((Local(1),)), 0_u64)),)),
                Operation::Dereference.of((Local(3),)),
            )),
        ),
    );
    let mut laboratory = small(method("MAIN", 0, body), 8192);
    assert_eq!(laboratory.call("MAIN", &[]), "\"deep09 08 07\"");
}

#[test]
fn deep_structures_are_marked_without_recursion() {
    let body = (
        store(0_u64, Local(0)),
        count_to(
            3000,
            (
                store(Operation::VariablePackage.of((1_u64,)), Local(1)),
                store(Local(0), Operation::Index.of((Local(1), 0_u64))),
                store(Operation::ReferenceOf.of((Local(1),)), Local(0)),
                Operation::CopyObject.of((0_u64, Local(1))),
            ),
        ),
        give("alive"),
    );
    assert_eq!(
        small(method("MAIN", 0, body), 1 << 17).call("MAIN", &[]),
        "\"alive\""
    );
}

#[test]
fn exhausted_memory_is_an_orderly_error() {
    let body = (
        store(Buffer(&[1; 100]), Local(0)),
        Operation::While.of((
            1_u64,
            store(Operation::Concatenate.of((Local(0), Local(0))), Local(0)),
        )),
    );
    let mut laboratory = small(
        (method("MAIN", 0, body), method("FINE", 0, give(1_u64))),
        8192,
    );
    let (mut machine, host) = laboratory.boot();
    for _ in 0..3 {
        assert_eq!(
            machine.call(host, Node::ROOT, "MAIN", &[]).unwrap_err(),
            Error::MemoryExhausted
        );
        assert_eq!(
            machine
                .call(host, Node::ROOT, "FINE", &[])
                .unwrap()
                .integer(),
            Ok(1)
        );
    }
}

#[test]
fn endless_recursion_is_an_orderly_error() {
    let terms = (
        method("MAIN", 0, give(invoke("MAIN", ()))),
        method("SELF", 0, Operation::While.of((1_u64, invoke("SELF", ())))),
    );
    let mut laboratory = small(terms, 1 << 16);
    assert_eq!(laboratory.call("MAIN", &[]), "MemoryExhausted");
    assert_eq!(laboratory.call("SELF", &[]), "MemoryExhausted");
}

#[test]
fn unloaded_code_survives_while_it_runs() {
    let table = seal(
        *b"SSDT",
        2,
        &assemble(method(
            "SUIC",
            0,
            (
                Operation::Unload.of(("\\HAND",)),
                invoke("\\TRSH", ()),
                give(6_u64),
            ),
        )),
    );
    let terms = (
        name("DATA", Buffer(&table)),
        name("HAND", 0_u64),
        method(
            "TRSH",
            0,
            count_to(500, store(Operation::Buffer.of((200_u64,)), Local(0))),
        ),
        method(
            "MAIN",
            0,
            (
                Operation::Load.of(("DATA", "HAND")),
                give(invoke("\\SUIC", ())),
            ),
        ),
    );
    let mut laboratory = small(terms, 1 << 14);
    let (mut machine, host) = laboratory.boot();
    for _ in 0..2 {
        assert_eq!(describe(machine.call(host, Node::ROOT, "MAIN", &[])), "0x6");
    }
}

#[test]
fn compaction_reports_the_free_memory() {
    let mut laboratory = small(
        method(
            "MAIN",
            0,
            store(Operation::Buffer.of((1000_u64,)), Local(0)),
        ),
        16384,
    );
    let (mut machine, host) = laboratory.boot();
    let before = machine.compact();
    for _ in 0..5 {
        machine.call(host, Node::ROOT, "MAIN", &[]).unwrap();
    }
    assert_eq!(machine.compact(), before);
    assert!(before < machine.capacity());
}

#[test]
fn unresolved_names_keep_their_code() {
    let mut laboratory = Laboratory::from_source(
        "Name (COPY, Package () {})
        Method (LOOK) {Return (DerefOf (COPY [1]))}",
    );
    let (mut machine, host) = laboratory.boot();
    let table = |terms: &str| seal(*b"SSDT", 2, &compile(terms));
    let noise = table("Name (NOIS, \"noise that moves the code behind it\")");
    let noise = machine.load(host, &noise).unwrap();
    let copying = table("Name (PACK, Package () {\\MISS, \\LATE}) COPY = PACK");
    let copying = machine.load(host, &copying).unwrap();
    machine.unload(host, copying).unwrap();
    machine.compact();
    assert_eq!(
        machine.call(host, Node::ROOT, "LOOK", &[]),
        Err(Error::UndefinedName)
    );
    machine.unload(host, noise).unwrap();
    machine.compact();
    machine.load(host, &table("Name (LATE, 5)")).unwrap();
    assert_eq!(describe(machine.call(host, Node::ROOT, "LOOK", &[])), "0x5");
    let copy = machine.find(Node::ROOT, "COPY").unwrap();
    assert_eq!(
        describe(machine.object(copy)),
        "Package[Uninitialized, 0x5]"
    );
}

#[test]
fn unresolved_names_keep_their_scope() {
    let mut laboratory = Laboratory::from_source(
        "Name (COPY, Package () {})
        Method (LOOK) {Return (DerefOf (COPY [0]))}",
    );
    laboratory.memory = used_memory(1 << 15);
    let (mut machine, host) = laboratory.boot();
    let terms = "Device (DEV0) {Name (PACK, Package () {LATE})} \\COPY = \\DEV0.PACK";
    let table = seal(*b"SSDT", 2, &compile(terms));
    let definition = machine.load(host, &table).unwrap();
    machine.unload(host, definition).unwrap();
    scorch(&mut machine);
    let late = machine.define(Node::ROOT, "LATE", &Object::Integer(5));
    let outcome = machine.call(host, Node::ROOT, "LOOK", &[]);
    assert_eq!(outcome, Ok(Object::Integer(5)));
    machine.remove(late.unwrap()).unwrap();
}

#[test]
fn hosts_may_remove_what_a_table_declared() {
    let mut laboratory = Laboratory::from_source("Name (FRST, 1)");
    laboratory.memory = used_memory(1 << 16);
    let (mut machine, host) = laboratory.boot();
    let names = |machine: &Machine<'_>| {
        let names = child_names(machine, Node::ROOT).into_iter().skip(9);
        names
            .map(|name| name.to_string())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let before = scorch(&mut machine);
    let terms =
        "Name (AAAA, 1) Device (BBBB) {Name (INNR, 1)} Name (CCCC, \"text\") Name (DDDD, 4)";
    let table = seal(*b"SSDT", 2, &compile(terms));
    for chosen in 0..16 {
        let definition = machine.load(host, &table).unwrap();
        let last = machine.define(Node::ROOT, "LAST", &Object::Integer(5));
        let mut expected = vec!["FRST", "AAAA", "BBBB", "CCCC", "DDDD", "LAST"];
        for position in (0..4).filter(|position| chosen >> position & 1 == 1) {
            let name = ["AAAA", "BBBB", "CCCC", "DDDD"][position];
            machine.remove(locate(&machine, name)).unwrap();
            expected.retain(|other| *other != name);
            assert_eq!(names(&machine), expected.join(" "));
            scorch(&mut machine);
        }
        machine.unload(host, definition).unwrap();
        assert_eq!(names(&machine), "FRST LAST", "{chosen}");
        machine.remove(last.unwrap()).unwrap();
        assert_eq!(scorch(&mut machine), before);
    }
}

#[test]
fn removed_names_do_not_hold_each_other() {
    let measure = |count: usize, chosen: usize| {
        let mut laboratory = Laboratory::from_source(
            "Event (EVNT) Method (HOLD, 1) {Local0 = Arg0 Wait (EVNT, 0xFFFF)}",
        );
        laboratory.memory = used_memory(1 << 15);
        let (mut machine, host) = laboratory.boot();
        let names = (0..count).map(|number| format!("Name (N{number:03}, 1)"));
        let names = names.collect::<Vec<_>>().join(" ");
        let definition = machine.load(host, &seal(*b"SSDT", 2, &compile(&names)));
        let node = Object::Node(locate(&machine, &format!("N{chosen:03}")));
        machine.spawn(locate(&machine, "HOLD"), &[node]).unwrap();
        machine.run(host);
        machine.unload(host, definition.unwrap()).unwrap();
        machine.capacity() - scorch(&mut machine)
    };
    let expected = measure(1, 0);
    for chosen in 0..5 {
        assert_eq!(measure(5, chosen), expected, "{chosen}");
    }
    let measure = |count: usize, chosen: usize| {
        let mut laboratory = Laboratory::from_source(
            "Event (EVNT) Method (HOLD, 1) {Local0 = Arg0 Wait (EVNT, 0xFFFF)}",
        );
        laboratory.memory = used_memory(1 << 15);
        let (mut machine, host) = laboratory.boot();
        let define = |number| {
            let name = format!("N{number:03}");
            let node = machine.define(Node::ROOT, &name, &Object::Buffer(&[1; 100]));
            node.unwrap()
        };
        let nodes: Vec<_> = (0..count).map(define).collect();
        let hold = locate(&machine, "HOLD");
        machine.spawn(hold, &[Object::Node(nodes[chosen])]).unwrap();
        machine.run(host);
        for node in nodes {
            machine.remove(node).unwrap();
        }
        machine.capacity() - scorch(&mut machine)
    };
    let expected = measure(1, 0);
    for chosen in 0..5 {
        assert_eq!(measure(5, chosen), expected, "{chosen}");
    }
}

#[test]
fn everything_in_use_survives_its_table() {
    let terms = "External (\\EVNT, EventObj)
        Mutex (MUT1, 0)
        Mutex (MUT2, 1)
        Mutex (MUT3, 2)
        Name (TEXT, \"some text\")
        Method (WORK, 1) {
            Name (TEMP, 1)
            Acquire (MUT1, 0xFFFF)
            Acquire (MUT2, 0xFFFF)
            Acquire (MUT3, 0xFFFF)
            Local0 = RefOf (TEXT)
            Local1 = Package () {\"one\", Package () {\"two\"}}
            If (Arg0) {
                Local5 = RefOf (MUT1)
                Local6 = RefOf (MUT2)
                Local7 = RefOf (MUT3)
            }
            Wait (\\EVNT, 0xFFFF)
            Debug = Concatenate (DerefOf (Local0), DerefOf (DerefOf (Local1 [1]) [0]))
            Return (TEMP)
        }";
    let table = seal(*b"SSDT", 2, &compile(terms));
    let wait = |has_references: u64| {
        let mut laboratory = Laboratory::from_source("Event (EVNT) Method (WAKE) {Signal (EVNT)}");
        laboratory.memory = used_memory(1 << 16);
        let (mut machine, host) = laboratory.boot();
        let before = scorch(&mut machine);
        let definition = machine.load(host, &table).unwrap();
        let work = locate(&machine, "WORK");
        let task = machine.spawn(work, &[has_references.into()]).unwrap();
        machine.run(host);
        machine.unload(host, definition).unwrap();
        let available = scorch(&mut machine);
        machine.call(host, Node::ROOT, "WAKE", &[]).unwrap();
        assert_eq!(machine.run(host), None);
        assert!(host.journal.contains(&"debug \"some texttwo\"".to_owned()));
        assert_eq!(machine.outcome(task), Err(Error::UndefinedName));
        machine.dismiss(host, task).unwrap();
        assert_eq!(scorch(&mut machine), before);
        machine.capacity() - available
    };
    let names_of_the_mutexes = 3 * 64;
    assert_eq!(wait(1), wait(0) + names_of_the_mutexes);
}

#[test]
fn running_code_survives_its_method_and_its_table() {
    let terms = "External (\\EVNT, EventObj)
        Method (WORK) {
            CopyObject (0, WORK)
            Wait (\\EVNT, 0xFFFF)
            Return (\"some \")
        }
        Method (CALL) {
            CopyObject (0, CALL)
            Local0 = WORK ()
            Return (Concatenate (Local0, \"text\"))
        }";
    let table = seal(*b"SSDT", 2, &compile(terms));
    let mut laboratory = Laboratory::from_source("Event (EVNT) Method (WAKE) {Signal (EVNT)}");
    laboratory.memory = used_memory(1 << 16);
    let (mut machine, host) = laboratory.boot();
    let before = scorch(&mut machine);
    let definition = machine.load(host, &table).unwrap();
    let task = machine.spawn(locate(&machine, "CALL"), &[]).unwrap();
    machine.run(host);
    machine.unload(host, definition).unwrap();
    scorch(&mut machine);
    machine.call(host, Node::ROOT, "WAKE", &[]).unwrap();
    let outcome = machine.complete(host, task);
    assert_eq!(describe(outcome), "\"some text\"");
    assert_eq!(scorch(&mut machine), before);
}

#[test]
fn copied_methods_survive_their_table() {
    let terms = "External (\\KEEP)
        Method (WORK) {Return (\"still here\")}
        CopyObject (DerefOf (RefOf (WORK)), \\KEEP)";
    let table = seal(*b"SSDT", 2, &compile(terms));
    let mut laboratory = Laboratory::from_source("Name (KEEP, 0)");
    laboratory.memory = used_memory(1 << 16);
    let (mut machine, host) = laboratory.boot();
    let definition = machine.load(host, &table).unwrap();
    machine.unload(host, definition).unwrap();
    scorch(&mut machine);
    let outcome = machine.call(host, Node::ROOT, "KEEP", &[]);
    assert_eq!(describe(outcome), "\"still here\"");
}

#[test]
fn no_other_device_inherits_the_tables_of_a_vanished_one() {
    for guest in ["Name (NEWS, 7)", "Debug = 7"] {
        let mut laboratory = Laboratory::from_source(
            "Method (MAIN) {LoadTable (\"SSDT\", \"\", \"\", \"\\\\DEV0\")}",
        );
        let guest = seal(*b"SSDT", 2, &compile(guest));
        laboratory.host.store(0x2000, &guest);
        let length = u32::try_from(guest.len()).unwrap();
        let entry = ("SSDT".to_owned(), 0x2000, length);
        laboratory.host.tables.push(entry);
        let (mut machine, host) = laboratory.boot();
        let device = seal(*b"SSDT", 2, &compile("Device (DEV0) {}"));
        for count in 2..6 {
            let definition = machine.load(host, &device).unwrap();
            machine.call(host, Node::ROOT, "MAIN", &[]).unwrap();
            machine.unload(host, definition).unwrap();
            machine.compact();
            assert_eq!(machine.definitions().count(), count);
        }
    }
}

#[test]
fn retired_code_lives_as_long_as_it_is_needed() {
    let keepers = "Name (KEP0, Package () {})
        Name (KEP1, Package () {})
        Name (KEP2, Package () {})
        Name (KEP3, Package () {})
        Name (KEP4, Package () {})
        Method (LOOK, 1) {Return (DerefOf (DerefOf (Arg0) [0]))}
        Method (DROP, 1) {CopyObject (Package () {}, Arg0)}";
    let mut laboratory = Laboratory::from_source(keepers);
    laboratory.memory = used_memory(1 << 16);
    let (mut machine, host) = laboratory.boot();
    let keeper =
        |machine: &Machine<'_>, number| Object::Node(locate(machine, &format!("KEP{number}")));
    for number in 0..5 {
        let node = keeper(&machine, number);
        machine.call(host, Node::ROOT, "DROP", &[node]).unwrap();
    }
    let before = scorch(&mut machine);
    let definitions = [0, 1, 2, 3, 4].map(|number| {
        let terms = format!(
            "External (\\KEP{number}, PkgObj)
            Name (PACK, Package () {{\\LAT{number}}})
            \\KEP{number} = PACK"
        );
        let definition = machine.load(host, &seal(*b"SSDT", 2, &compile(&terms)));
        machine.unload(host, definition.unwrap()).unwrap();
        machine.compact()
    });
    assert!(definitions.is_sorted_by(|left, right| left > right));
    for number in [1, 3] {
        let node = keeper(&machine, number);
        machine.call(host, Node::ROOT, "DROP", &[node]).unwrap();
        scorch(&mut machine);
    }
    for number in [0, 2, 4] {
        let node = keeper(&machine, number);
        let late = machine
            .define(
                Node::ROOT,
                &format!("LAT{number}"),
                &Object::Integer(number),
            )
            .unwrap();
        let outcome = machine.call(host, Node::ROOT, "LOOK", &[node]);
        assert_eq!(outcome, Ok(Object::Integer(number)));
        machine.remove(late).unwrap();
        machine.call(host, Node::ROOT, "DROP", &[node]).unwrap();
        scorch(&mut machine);
    }
    assert_eq!(scorch(&mut machine), before);
}

#[test]
fn scopes_in_use_survive_their_table() {
    let waiting = seal(
        *b"SSDT",
        2,
        &compile(
            "External (\\EVNT, EventObj)
            External (\\OTHR, DeviceObj)
            Scope (\\OTHR) {
                Wait (\\EVNT, 0xFFFF)
                Name (INNR, 1)
                Debug = TEXT
            }",
        ),
    );
    let terms = format!(
        "Event (EVNT)
        Name (TEXT, \"finished\")
        Name (HAND, 0)
        Name (DATA, Buffer () {{{}}})
        Method (WAKE) {{Signal (EVNT)}}
        Method (WORK) {{Load (DATA, HAND) Unload (HAND)}}",
        waiting
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut laboratory = Laboratory::from_source(&terms);
    laboratory.memory = used_memory(1 << 16);
    let (mut machine, host) = laboratory.boot();
    let table = seal(*b"SSDT", 2, &compile("Device (\\OTHR) {}"));
    let definition = machine.load(host, &table).unwrap();
    let task = machine.spawn(locate(&machine, "WORK"), &[]).unwrap();
    machine.run(host);
    machine.unload(host, definition).unwrap();
    let names = child_names(&machine, Node::ROOT);
    scorch(&mut machine);
    machine.call(host, Node::ROOT, "WAKE", &[]).unwrap();
    assert_eq!(machine.run(host), None);
    assert_eq!(machine.outcome(task), Ok(Some(Object::Integer(u64::MAX))));
    let errors: Vec<_> = host.faults.iter().map(|fault| fault.error).collect();
    assert_eq!(errors, [Error::StaleHandle]);
    assert!(host.journal.contains(&"debug \"finished\"".to_owned()));
    assert_eq!(child_names(&machine, Node::ROOT), names);
}

#[test]
fn a_scope_in_use_is_not_given_to_another_device() {
    let waiting = compile(
        "External (\\OTHR, DeviceObj)
        External (\\EVNT, EventObj)
        Method (WORK) {Scope (\\OTHR) {Wait (\\EVNT, 0xFFFF) Debug = NUMB}}",
    );
    let waiting = seal(*b"SSDT", 2, &waiting);
    let device = seal(*b"SSDT", 2, &compile("Device (\\OTHR) {}"));
    let others: Vec<_> = (0..64)
        .map(|index| format!("Device (DE{index:02X}) {{Name (NUMB, 1)}}"))
        .collect();
    let others = others.concat();
    for shift in 0..8 {
        let mut laboratory =
            Laboratory::from_source("Event (EVNT) Name (NUMB, 0) Method (WAKE) {Signal (EVNT)}");
        laboratory.memory = used_memory(1 << 16);
        let (mut machine, host) = laboratory.boot();
        let device = machine.load(host, &device).unwrap();
        machine.load(host, &waiting).unwrap();
        let task = machine.spawn(locate(&machine, "WORK"), &[]).unwrap();
        machine.run(host);
        machine.unload(host, device).unwrap();
        machine.compact();
        let others = format!("Name (DATA, Buffer ({}) {{}}) {others}", shift * 16);
        let others = seal(*b"SSDT", 2, &compile(&others));
        machine.load(host, &others).unwrap();
        machine.call(host, Node::ROOT, "WAKE", &[]).unwrap();
        machine.complete(host, task).unwrap();
        assert_eq!(host.journal, ["debug 0x0"], "{shift}");
    }
}

#[test]
fn running_code_survives_without_its_caller() {
    let terms = "External (\\EVNT, EventObj)
        Method (WORK) {
            CopyObject (0, WORK)
            Wait (\\EVNT, 0xFFFF)
            Return (\"some text\")
        }";
    let mut laboratory = Laboratory::from_source("Event (EVNT) Method (WAKE) {Signal (EVNT)}");
    laboratory.memory = used_memory(1 << 16);
    let (mut machine, host) = laboratory.boot();
    let table = seal(*b"SSDT", 2, &compile(terms));
    let definition = machine.load(host, &table).unwrap();
    let task = machine.spawn(locate(&machine, "WORK"), &[]).unwrap();
    machine.run(host);
    machine.unload(host, definition).unwrap();
    scorch(&mut machine);
    machine.call(host, Node::ROOT, "WAKE", &[]).unwrap();
    let outcome = machine.complete(host, task);
    assert_eq!(describe(outcome), "\"some text\"");
}

#[test]
fn copies_are_as_alive_as_their_originals() {
    let terms = "Name (PACK, Package () {\"text\", Buffer () {1, 2}, Package () {\"deep\", 5}})";
    for body in [
        "Local0 = PACK Sleep (1) Return (Local0)",
        "Local0 = Package () {PACK} Local0 [0] = PACK Sleep (1) Return (DerefOf (Local0 [0]))",
        "Name (COPY, 0) CopyObject (PACK, COPY) Sleep (1) Return (COPY)",
        "Local0 = PACK Local1 = Local0 Local0 = 0 Sleep (1) Local2 = Local1 Sleep (1) Return (Local2)",
        "Package () {\"text\", Buffer () {1, 2}, Package () {\"deep\", 5}} Sleep (1)",
    ] {
        assert_eq!(
            run_scorched(terms, body),
            "Package[\"text\", Buffer([01, 02]), Package[\"deep\", 0x5]]",
            "{body}"
        );
    }
}

fn nested(term: &str, depth: usize) -> String {
    format!("{}{term}{}", "Add (0, ".repeat(depth), ")".repeat(depth))
}

fn spoiled(devices: &str, value: &str, field: &str) -> Laboratory {
    let call = format!("SPOI ({})", [value; 7].join(", "));
    let calls = (0..16).rev().map(|depth| nested(&call, depth));
    let calls = calls.collect::<Vec<_>>().join(" Local0 = ");
    let mut laboratory = Laboratory::from_source(&format!(
        "Method (SPOI, 7) {{
            Local0 = Arg0 Local1 = Arg1 Local2 = Arg2 Local3 = Arg3
            Local4 = Arg4 Local5 = Arg5 Local6 = Arg6 Local7 = Arg0
            Return (0)
        }}
        {devices}
        Method (MAIN) {{Local0 = {calls} Sleep (10) Return ({field})}}"
    ));
    laboratory.memory = used_memory(1 << 15);
    laboratory.host.is_recording = true;
    laboratory
}

fn occupy(machine: &mut Machine<'_>) -> Vec<Node> {
    machine.compact();
    let mut nodes = Vec::new();
    for size in [1000, 100, 16] {
        let bytes = vec![0; size];
        while let Ok(node) = machine.define(
            Node::ROOT,
            &format!("Z{:03}", nodes.len()),
            &Object::Buffer(&bytes),
        ) {
            nodes.push(node);
        }
    }
    machine.remove(nodes.remove(1)).unwrap();
    nodes
}

fn run_among_zeros(laboratory: &mut Laboratory) -> String {
    let (mut machine, host) = laboratory.boot();
    let task = machine.spawn(locate(&machine, "MAIN"), &[]).unwrap();
    let time = machine.run(host).unwrap();
    let nodes = occupy(&mut machine);
    host.is_locked_by_firmware = true;
    host.idle(time);
    while let Some(time) = machine.run(host) {
        machine.compact();
        host.is_locked_by_firmware = false;
        host.idle(time);
    }
    for node in nodes {
        let content = machine.object(node).unwrap();
        assert!(content.buffer().unwrap().iter().all(|byte| *byte == 0));
    }
    describe(machine.outcome(task).map(Option::unwrap))
}

const SPOILS: [&str; 2] = ["Buffer (16) {}", "0x0101010101010101"];

#[test]
fn waiting_transfers_hold_no_stale_cells() {
    let devices = "OperationRegion (REGS, SystemIO, 0x100, 0x10)
        Field (REGS, ByteAcc, Lock, Preserve) {INDX, 8, DATA, 8}
        IndexField (INDX, DATA, ByteAcc, NoLock, Preserve) {FLD0, 8}
        BankField (REGS, INDX, 5, ByteAcc, NoLock, Preserve) {Offset (4), FLD1, 8}";
    for value in SPOILS {
        for (field, depth) in (0..24).map(|number| (["FLD0", "FLD1"][number % 2], number / 2)) {
            let field = nested(field, depth);
            let outcome = run_among_zeros(&mut spoiled(devices, value, &field));
            assert_eq!(outcome, "0x0", "{field}");
        }
    }
}

#[test]
fn waiting_searches_hold_no_stale_cells() {
    let devices = "Device (PCI0) {
            Method (_HID) {Sleep (10) Return (\"PNP0A08\")}
            Device (DEV0) {
                Method (_ADR) {Sleep (10) Return (0x00010002)}
                Method (_HID) {Sleep (10) Return (\"PNP0C02\")}
                OperationRegion (CONF, PCI_Config, 0, 0x40)
                Field (CONF, ByteAcc, NoLock, Preserve) {INDX, 8, DATA, 8}
                IndexField (INDX, DATA, ByteAcc, NoLock, Preserve) {FLD0, 8}
                BankField (CONF, INDX, 5, ByteAcc, NoLock, Preserve) {Offset (4), FLD1, 8}
            }
        }";
    let function = "function: Function { segment: 0, bus: 0, device: 1, function: 2 }";
    for value in SPOILS {
        for (field, depth) in
            (0..36).map(|number| (["FLD0", "FLD1", "INDX"][number % 3], number / 3))
        {
            let field = nested(&format!("\\PCI0.DEV0.{field}"), depth);
            let mut laboratory = spoiled(devices, value, &field);
            assert_eq!(run_among_zeros(&mut laboratory), "0x0", "{field}");
            let journal = laboratory.host.journal.iter();
            let mut accesses = journal.filter(|entry| entry.contains("Configuration"));
            assert!(accesses.clone().count() > 0);
            assert!(accesses.all(|entry| entry.contains(function)), "{field}");
        }
    }
}

#[test]
fn unclaimed_memory_is_never_believed() {
    let measure = |pattern: u8| {
        let mut memory = vec![pattern; 1 << 14];
        let mut machine = Machine::new(&mut memory).unwrap();
        let content = Object::Buffer(&[7; 100]);
        let node = machine.define(Node::ROOT, "TEMP", &content).unwrap();
        machine.remove(node).unwrap();
        let available = machine.compact();
        let content = vec![7; available - 80];
        let largest = machine.define(Node::ROOT, "HUGE", &Object::Buffer(&content));
        assert!(largest.is_ok(), "{pattern:#X}");
        machine.capacity() - available
    };
    let expected = measure(0);
    for pattern in [0x01, 0x02, 0x04, 0x08, 0x10, 0x55, 0xAA, 0xFF] {
        assert_eq!(measure(pattern), expected, "{pattern:#X}");
    }
}

#[test]
fn free_memory_is_one_piece() {
    let mut memory = used_memory(1 << 15);
    let mut machine = Machine::new(&mut memory).unwrap();
    for number in 0..40 {
        let text = "A".repeat(number);
        let name = format!("N{number:03}");
        machine
            .define(Node::ROOT, &name, &Object::from(text.as_str()))
            .unwrap();
        let available = scorch(&mut machine);
        let content = vec![7; available - 80];
        let largest = machine.define(Node::ROOT, "HUGE", &Object::Buffer(&content));
        assert_eq!(machine.compact(), 0);
        machine.remove(largest.unwrap()).unwrap();
        let content = vec![7; available - 79];
        let excessive = machine.define(Node::ROOT, "HUGE", &Object::Buffer(&content));
        assert_eq!(excessive, Err(Error::MemoryExhausted));
    }
}

#[test]
fn bytes_are_never_taken_for_values() {
    let numbers = (0..0x4000_u32).flat_map(|number| [number; 4]);
    let hostile: Vec<_> = numbers.flat_map(u32::to_le_bytes).collect();
    let measure = |content: &[u8]| {
        let mut memory = used_memory(1 << 20);
        let mut machine = Machine::new(&mut memory).unwrap();
        let mut define = |name, content| {
            let node = machine.define(Node::ROOT, name, &Object::Buffer(content));
            node.unwrap()
        };
        let innocent = vec![0; 0x1_0000];
        let nodes = [define("KEEP", &innocent), define("NOIS", content)];
        let available = machine.compact();
        assert_eq!(machine.object(nodes[0]), Ok(Object::Buffer(&innocent)));
        assert_eq!(machine.object(nodes[1]), Ok(Object::Buffer(content)));
        machine.capacity() - available
    };
    assert_eq!(measure(&hostile), measure(&vec![0; hostile.len()]));
}

#[test]
fn collections_cost_their_work() {
    let waste = |rounds: u64| {
        price(&format!(
            "Method (MAIN) {{Local0 = {rounds} While (Local0--) {{Local1 = Buffer (5000) {{}}}}}}"
        ))
    };
    assert!(waste(300) > 3 * waste(100) + 50_000);
    let keepers: Vec<_> = (0..50).map(|number| format!("K{number:03}")).collect();
    let tables = keepers.iter().map(|name| {
        let terms = format!(
            "External (\\{name}, PkgObj) Name (PACK, Package () {{\\LATE}}) \\{name} = PACK"
        );
        seal(
            *b"SSDT",
            2,
            &compile(&terms.replace("PACK", &name.replace('K', "P"))),
        )
    });
    let tables: Vec<_> = tables.collect();
    let declarations: Vec<_> = keepers
        .iter()
        .map(|name| format!("Name ({name}, Package () {{}})"))
        .collect();
    let terms = format!(
        "{} Method (MAIN) {{Local0 = 300 While (Local0--) {{Local1 = Buffer (5000) {{}}}}}}",
        declarations.join(" ")
    );
    let collect = |is_unloaded: bool| {
        price_of(&terms, |machine, host| {
            for table in &tables {
                if let Ok(definition) = machine.load(host, table)
                    && is_unloaded
                {
                    machine.unload(host, definition).unwrap();
                }
            }
            let _ = machine.call(host, Node::ROOT, "MAIN", &[]);
        })
    };
    assert!(collect(true) > collect(false) + 2000);
}
