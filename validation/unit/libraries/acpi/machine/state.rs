// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the limits that keep every machine alive and of its predefined objects.

use acpi::bytecode::assembly::{Buffer, Term};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::{Debug, Local};
use acpi::foundation::error::Error;
use acpi::machine::namespace::Node;
use acpi::machine::object::ObjectType;
use acpi::machine::state::{Limits, Machine};

use crate::{Laboratory, assemble, give, method, name, path, seal, store, used_memory};

#[test]
fn a_fresh_machine_knows_the_predefined_scopes() {
    let mut memory = [0; 4096];
    let machine = Machine::new(&mut memory).unwrap();
    for name in ["\\_GPE", "\\_PR", "\\_SB", "\\_SI", "\\_TZ"] {
        assert_eq!(
            machine.kind(machine.find(Node::ROOT, name).unwrap()),
            Ok(ObjectType::Device)
        );
    }
    assert_eq!(
        machine.kind(machine.find(Node::ROOT, "\\_GL").unwrap()),
        Ok(ObjectType::Mutex)
    );
    assert_eq!(
        machine.kind(machine.find(Node::ROOT, "\\_OSI").unwrap()),
        Ok(ObjectType::Method)
    );
    assert_eq!(machine.definitions().count(), 0);
    assert_eq!(machine.integer_mask(), u64::MAX);
    assert_eq!(machine.fault(), None);
}

#[test]
fn a_task_gets_a_minute_by_default() {
    let expected = Limits {
        operations: 1 << 28,
        time: 600_000_000,
    };
    assert_eq!(Limits::default(), expected);
}

#[test]
fn endless_loops_run_out_of_operations() {
    let mut laboratory = Laboratory::new((
        method("MAIN", 0, Operation::While.of((1_u64, ()))),
        method("FINE", 0, give(1_u64)),
    ));
    laboratory.limits = Some(Limits {
        operations: 100_000,
        ..Limits::default()
    });
    let (mut machine, host) = laboratory.boot();
    assert_eq!(machine.limits().operations, 100_000);
    assert_eq!(
        machine.call(host, Node::ROOT, "MAIN", &[]).unwrap_err(),
        Error::OperationsExhausted
    );
    assert_eq!(machine.fault().unwrap().error, Error::OperationsExhausted);
    assert_eq!(
        machine.fault().unwrap().method,
        machine.find(Node::ROOT, "MAIN").ok()
    );
    assert_eq!(
        machine
            .call(host, Node::ROOT, "FINE", &[])
            .unwrap()
            .integer(),
        Ok(1)
    );
}

#[test]
fn slow_code_runs_out_of_time() {
    let mut laboratory = Laboratory::new(method(
        "MAIN",
        0,
        Operation::While.of((1_u64, Operation::Stall.of((200_u64,)))),
    ));
    laboratory.limits = Some(Limits {
        time: 1_000_000,
        ..Limits::default()
    });
    let (mut machine, host) = laboratory.boot();
    let start = host.clock;
    assert_eq!(
        machine.call(host, Node::ROOT, "MAIN", &[]).unwrap_err(),
        Error::TimeExhausted
    );
    assert!(host.clock - start < 2_000_000);
}

const LARGE: usize = 1 << 16;
const BUDGET: u64 = 1 << 20;

fn rounds(terms: impl Term, body: impl Term) -> u64 {
    let mut laboratory = Laboratory::new((
        name("COUN", 0_u64),
        terms,
        method(
            "MAIN",
            0,
            Operation::While.of((1_u64, (Operation::Increment.of(("COUN",)), body))),
        ),
    ));
    laboratory.memory = used_memory(1 << 22);
    laboratory.limits = Some(Limits {
        operations: BUDGET,
        ..Limits::default()
    });
    let (mut machine, host) = laboratory.boot();
    assert_eq!(
        machine.call(host, Node::ROOT, "MAIN", &[]).unwrap_err(),
        Error::OperationsExhausted
    );
    let count = machine.find(Node::ROOT, "COUN").unwrap();
    machine.object(count).unwrap().integer().unwrap()
}

#[test]
fn large_data_costs_its_size() {
    let long = "A".repeat(LARGE);
    let nested = "AAAA.".repeat(LARGE / 5) + "AAAA";
    let affordable = 2 * BUDGET / u64::try_from(LARGE / 16).unwrap();
    let source = || (name("SOUR", long.as_str()), name("TARG", long.as_str()));
    assert!(rounds(source(), store(path("SOUR"), "TARG")) < affordable);
    assert!(
        rounds(
            source(),
            Operation::LogicalEqual.of((path("SOUR"), path("TARG")))
        ) < affordable
    );
    let buffers = (
        name("SOUR", Buffer(long.as_bytes())),
        name("TARG", Buffer(long.as_bytes())),
    );
    assert!(rounds(buffers, store(path("SOUR"), "TARG")) < affordable);
    let resolve =
        Operation::ConditionalReferenceOf.of((Operation::Dereference.of(("PATH",)), Local(0)));
    let terms = (name("PATH", nested.as_str()), name("AAAA", 1_u64));
    assert!(rounds(terms, (store(path("PATH"), Local(1)), resolve)) < affordable);
}

#[test]
fn failing_statements_cost_what_they_skip() {
    let mut code = assemble((name("COUN", 0_u64), store(1_u64, Debug)));
    let mut body = assemble((1_u64, Operation::Increment.of(("COUN",))));
    body.push(0x0D);
    body.extend(vec![b'A'; LARGE]);
    let length = u32::try_from(body.len() + 4).unwrap();
    code.push(0xA2);
    code.push(0xC0 | u8::try_from(length & 0x0F).unwrap());
    code.extend_from_slice(&(length >> 4).to_le_bytes()[..3]);
    code.extend(body);
    let mut memory = used_memory(1 << 20);
    let mut machine = Machine::new(&mut memory).unwrap();
    machine.set_limits(Limits {
        operations: BUDGET,
        ..Limits::default()
    });
    let mut laboratory = Laboratory::new(());
    let outcome = machine.load(&mut laboratory.host, &seal(*b"DSDT", 2, &code));
    assert_eq!(outcome, Err(Error::OperationsExhausted));
    let affordable = usize::try_from(BUDGET).unwrap() / (LARGE / 16);
    assert!((1..=affordable + 1).contains(&laboratory.host.faults.len()));
}

#[test]
fn long_lists_of_mutexes_cost_their_length() {
    let count = 2000_u64;
    let mutexes: Vec<_> = (0..count).map(|number| format!("M{number:03X}")).collect();
    let declarations: Vec<_> = mutexes
        .iter()
        .map(|mutex| Operation::Mutex.of((mutex.as_str(), 0_u8)))
        .collect();
    let acquisitions: Vec<_> = mutexes
        .iter()
        .map(|mutex| Operation::Acquire.of((mutex.as_str(), 0_u16)))
        .collect();
    let names: Vec<_> = mutexes.iter().map(|mutex| path(mutex)).collect();
    let terms = (
        declarations.as_slice(),
        name(
            "LIST",
            Operation::VariablePackage.of((count, names.as_slice())),
        ),
    );
    let round = || path("COUN");
    let oldest = || {
        Operation::Dereference
            .of((Operation::Index.of((path("LIST"), Operation::Modulo.of((round(), count)))),))
    };
    let body = (
        Operation::If.of((
            Operation::LogicalEqual.of((round(), 1_u64)),
            (
                acquisitions.as_slice(),
                Operation::Release.of(("M000",)),
                Operation::Acquire.of(("M000", 0_u16)),
            ),
        )),
        Operation::Release.of((oldest(),)),
        Operation::Acquire.of((oldest(), 0_u16)),
    );
    assert!(rounds(terms, body) < 2 * BUDGET / count);
}
