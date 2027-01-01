// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that syntax trees fit into any memory, need little and never lean on the stack.

use acpi::language::document::diagnostic::Problem;
use acpi::language::document::program::Program;

use crate::{block, used_memory, write};

const NODE_SIZE: usize = 40;

fn least_memory(source: &str) -> usize {
    let mut memory = used_memory(1 << 20);
    let mut fits = |size: usize| match Program::parse(source, &(), &mut memory[..size]) {
        Ok(_) => true,
        Err(diagnostic) => {
            assert_eq!(diagnostic.problem, Problem::OutOfMemory);
            false
        }
    };
    let [mut low, mut high] = [0, 1 << 20];
    while low < high {
        let middle = usize::midpoint(low, high);
        if fits(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

#[test]
fn every_term_costs_one_node() {
    let base = least_memory(&block(""));
    assert!(base <= 24 * NODE_SIZE, "{base}");
    for (statement, nodes) in [
        ("Noop ", 1),
        ("Local0++ ", 2),
        ("Local0 += 1 ", 4),
        ("Local0 = Local1 + 5 ", 6),
        ("Acquire (MTX0, 0xFFFF) ", 3),
        ("Acquire (MTX0, 1 + 2) ", 4),
    ] {
        for count in [1, 2, 10, 1000] {
            let size = least_memory(&block(&statement.repeat(count)));
            assert_eq!(size, base + count * nodes * NODE_SIZE, "{statement}");
        }
    }
}

#[test]
fn data_costs_little_more_than_its_bytes() {
    let cost = |start: &str, item: &str| {
        let size = |count: usize| {
            let items = item.repeat(count);
            least_memory(&block(&format!("Name (DATA, {start} () {{{items}}})")))
        };
        (size(2 * NODE_SIZE) - size(NODE_SIZE)) / NODE_SIZE
    };
    for (number, bytes) in [
        ("1, ", 1),
        ("1 + 2, ", 1),
        ("(1 + 2), ", 1),
        ("\"A\", ", 2),
        ("(\"A\"), ", 2),
    ] {
        assert_eq!(cost("Buffer", number), bytes, "{number}");
    }
    for descriptor in ["FixedIO (1, 8) ", "FixedIO (1 + 2, 8, PORT) "] {
        let bytes = cost("ResourceTemplate", descriptor);
        assert_eq!(bytes, 2 * NODE_SIZE, "{descriptor}");
    }
}

#[test]
fn memory_needs_no_alignment_and_no_preparation() {
    let source = block("Name (ABCD, 5) Method (MAIN) { Return (ABCD) }");
    let mut memory = [0xA5; 4096];
    let expected = write(&Program::parse(&source, &(), &mut memory).unwrap());
    for start in 0..16 {
        memory.fill(u8::try_from(start * 17).unwrap());
        let program = Program::parse(&source, &(), &mut memory[start..]).unwrap();
        assert_eq!(write(&program), expected);
        let text = program.to_string();
        let decoded = Program::decode(&expected, &(), &mut memory[start..]).unwrap();
        assert_eq!(decoded.to_string(), text);
    }
}

#[test]
fn depth_costs_no_stack() {
    const DEPTH: usize = 5000;
    let mut memory = used_memory(1 << 23);
    for (start, open, middle, close, end) in [
        ("", "If (Local0) {", "Noop", "}", ""),
        ("", "While (Local0) {", "Break", "}", ""),
        ("Local0 = ", "~", "Local1", "", ""),
        ("Local0 = ", "(", "Local1", ")", ""),
        ("Local0 = ", "Add (", "Local1", ", 1)", ""),
        ("Return (", "Package () {", "5", "}", ")"),
        ("Method (ABCD, 1) {} Return (", "ABCD (", "5", ")", ")"),
        ("Return (", "", "Local0", " [1]", ")"),
        ("Return (", "", "Local0", " + 1", ")"),
        ("", "", "If (One) {}", " ElseIf (One) {}", ""),
    ] {
        let [open, close] = [open, close].map(|text| text.repeat(DEPTH));
        let source = block(&[start, &open, middle, &close, end].concat());
        let program = Program::parse(&source, &(), &mut memory).unwrap();
        let table = write(&program);
        assert!(program.inspect().count() <= 3 * DEPTH);
        let text = program.to_string();
        let decoded = Program::decode(&table, &(), &mut memory).unwrap();
        assert_eq!(decoded.to_string(), text);
    }
}
