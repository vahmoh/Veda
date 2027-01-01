// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the memory region: every size and alignment is accepted or refused in an orderly way.

use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::Local;
use acpi::foundation::error::Error;
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::machine::state::Machine;

use crate::{Laboratory, assemble, give, method, price, seal, store, used_memory};

#[test]
fn every_size_is_handled() {
    let table = seal(*b"DSDT", 2, &assemble(method("MAIN", 0, give(5_u64))));
    let mut memory = used_memory(4096);
    let mut has_succeeded = false;
    for size in 0..4096 {
        let mut laboratory = Laboratory::new(());
        let outcome = Machine::new(&mut memory[..size]).and_then(|mut machine| {
            machine.load(&mut laboratory.host, &table)?;
            machine
                .call(&mut laboratory.host, Node::ROOT, "MAIN", &[])?
                .integer()
        });
        assert!(
            matches!(outcome, Ok(5) | Err(Error::MemoryExhausted)),
            "{size}: {outcome:?}"
        );
        assert!(!has_succeeded || outcome.is_ok(), "{size}");
        has_succeeded = outcome.is_ok();
    }
    assert!(has_succeeded);
}

#[test]
fn every_alignment_is_handled() {
    let table = seal(*b"DSDT", 2, &assemble(method("MAIN", 0, give(5_u64))));
    let mut memory = used_memory(8192);
    for offset in 0..32 {
        let mut laboratory = Laboratory::new(());
        let mut machine = Machine::new(&mut memory[offset..]).unwrap();
        machine.load(&mut laboratory.host, &table).unwrap();
        let outcome = machine.call(&mut laboratory.host, Node::ROOT, "MAIN", &[]);
        assert_eq!(outcome.unwrap().integer(), Ok(5));
    }
}

#[test]
fn only_whole_cells_are_used() {
    let mut memory = used_memory(1 << 13);
    let start = memory.as_ptr().align_offset(16);
    for length in 4096..4200 {
        let machine = Machine::new(&mut memory[start..][..length]).unwrap();
        assert_eq!(machine.capacity(), length / 16 * 16);
    }
}

#[test]
fn growing_texts_leave_their_neighbors_alone() {
    let mut laboratory = Laboratory::from_source(
        "Name (AAAA, \"\") Name (BBBB, \"\") Method (SAVE, 1) {AAAA = Arg0 BBBB = Arg0}",
    );
    let (mut machine, host) = laboratory.boot();
    let nodes = ["AAAA", "BBBB"].map(|name| machine.find(Node::ROOT, name).unwrap());
    for length in (0..100).chain((0..100).rev()) {
        let text = "x".repeat(length);
        let arguments = [Object::from(text.as_str())];
        machine.call(host, Node::ROOT, "SAVE", &arguments).unwrap();
        for node in nodes {
            assert_eq!(machine.object(node), Ok(arguments[0]), "{length}");
        }
    }
}

#[test]
fn copied_bytes_are_never_taken_for_values() {
    let mut laboratory = Laboratory::from_source(
        "Name (DATA, Buffer (4000) {}) Name (COPY, 0)
        Method (SAVE, 1) {Local0 = Arg0 Local1 = Local0 CopyObject (Local1, COPY)}",
    );
    let (mut machine, host) = laboratory.boot();
    let nodes = ["DATA", "COPY"].map(|name| machine.find(Node::ROOT, name).unwrap());
    for tag in 2_u32..=4 {
        let cells = (0_u32..4096).flat_map(|cell| [tag, cell, 0, 0]);
        let bytes: Vec<u8> = cells.flat_map(u32::to_le_bytes).collect();
        let arguments = [Object::Buffer(&bytes)];
        machine.call(host, Node::ROOT, "SAVE", &arguments).unwrap();
        for _ in 0..3 {
            machine.compact();
        }
        assert_eq!(machine.object(nodes[0]), Ok(Object::Buffer(&[0; 4000])));
        assert_eq!(machine.object(nodes[1]), Ok(arguments[0]));
    }
}

#[test]
fn free_spans_are_reused_and_split() {
    let sizes = [900_u64, 20, 300, 0, 45, 700, 16, 17, 15];
    let stores: Vec<_> = sizes
        .iter()
        .map(|size| store(Operation::Buffer.of((*size,)), Local(0)))
        .collect();
    let body = (
        store(0_u64, Local(1)),
        Operation::While.of((
            Operation::LogicalLess.of((Local(1), 300_u64)),
            (stores.as_slice(), Operation::Increment.of((Local(1),))),
        )),
        give(Operation::SizeOf.of((Local(0),))),
    );
    let mut laboratory = Laboratory::new(method("MAIN", 0, body));
    laboratory.memory = used_memory(8192);
    assert_eq!(laboratory.call("MAIN", &[]), "0xF");
}

#[test]
fn machines_describe_themselves_briefly() {
    let mut memory = used_memory(1 << 16);
    let machine = Machine::new(&mut memory).unwrap();
    let text = format!("{machine:?}");
    assert!(text.contains("Memory { cells: 409"), "{text}");
    assert!(text.len() < 2000, "{text}");
}

#[test]
fn names_and_data_share_the_memory() {
    let terms = "Method (MAKE) {Name (TEMP, 1)}
        Method (FILL) {Local0 = Buffer (1000) {}}
        Method (LARG) {
            Name (LAST, 1)
            Local0 = Buffer (16000) {}
            Return (SizeOf (Local0))
        }
        Method (MANY) {
            Local0 = Buffer (1000) {}
            Name (NAM0, 0) Name (NAM1, 0) Name (NAM2, 0) Name (NAM3, 0) Name (NAM4, 0)
            Name (NAM5, 0) Name (NAM6, 0) Name (NAM7, 0) Name (NAM8, 0) Name (NAM9, 0)
            Return (SizeOf (Local0))
        }";
    for (waste, use_up, expected) in [("MAKE", "LARG", 16_000), ("FILL", "MANY", 1_000)] {
        for repetitions in 0..100 {
            let mut laboratory = Laboratory::from_source(terms);
            laboratory.memory = used_memory(1 << 16);
            let (mut machine, host) = laboratory.boot();
            let count = if waste == "MAKE" {
                repetitions * 10
            } else {
                repetitions
            };
            for _ in 0..count {
                machine.call(host, Node::ROOT, waste, &[]).unwrap();
            }
            let outcome = machine.call(host, Node::ROOT, use_up, &[]);
            assert_eq!(outcome, Ok(expected.into()), "{waste} {count}");
        }
    }
}

#[test]
fn data_costs_its_size_once() {
    assert!((1000..1100).contains(&price("Method (MAIN) {Local0 = Buffer (16000) {}}")));
    let copy = "Name (LONG, Buffer (16000) {}) Method (MAIN) {Local0 = LONG}";
    assert!((2000..2100).contains(&price(copy)));
    assert!((200..350).contains(&price("Method (MAIN) {Local0 = Package (200) {}}")));
}

#[test]
fn removed_objects_return_their_exact_size() {
    let mut memory = used_memory(1 << 15);
    let mut machine = Machine::new(&mut memory).unwrap();
    let mut define = |number: usize| {
        let content = vec![1; number * 16];
        let name = format!("N{number:03}");
        let node = machine.define(Node::ROOT, &name, &Object::Buffer(&content));
        node.unwrap()
    };
    let nodes: Vec<_> = (0..40).map(&mut define).collect();
    let mut available = machine.compact();
    for number in [7, 30, 8, 20, 22, 21, 0, 39, 31, 1, 2, 3] {
        machine.remove(nodes[number]).unwrap();
        let grown = machine.compact();
        assert_eq!(grown - available, 16 * (4 + 1 + number), "{number}");
        available = grown;
    }
}
