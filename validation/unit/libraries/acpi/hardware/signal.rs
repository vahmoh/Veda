// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of events that arrive through pins and through interrupts of their own.

use acpi::bytecode::assembly::Term;
use acpi::bytecode::token::Token::Argument;
use acpi::foundation::error::Error;
use acpi::hardware::signal::{service_interrupt, service_pin};
use acpi::machine::namespace::Node;
use acpi::machine::state::Machine;
use acpi::resource::interrupt::Trigger;

use crate::{Laboratory, device, method, name, store};

fn devices() -> impl Term {
    (
        name("MARK", 0_u64),
        device(
            "PINS",
            (
                method("_E05", 0, store(0xE05_u64, "MARK")),
                method("_L06", 0, store(0xF06_u64, "MARK")),
                method("_EVT", 1, store(Argument(0), "MARK")),
            ),
        ),
        device("BARE", ()),
    )
}

fn mark(machine: &Machine<'_>) -> u64 {
    let mark = machine.find(Node::ROOT, "MARK").unwrap();
    machine.object(mark).unwrap().integer().unwrap()
}

#[test]
fn pins_prefer_the_method_named_after_them() {
    let mut laboratory = Laboratory::new(devices());
    let (mut machine, host) = laboratory.boot();
    let pins = machine.find(Node::ROOT, "PINS").unwrap();
    for (pin, trigger, expected) in [
        (5, Trigger::Edge, 0xE05),
        (6, Trigger::Level, 0xF06),
        (5, Trigger::Level, 5),
        (7, Trigger::Edge, 7),
        (0x105, Trigger::Edge, 0x105),
    ] {
        service_pin(&mut machine, host, pins, pin, trigger).unwrap();
        assert_eq!(mark(&machine), expected);
    }
}

#[test]
fn interrupts_are_passed_by_number() {
    let mut laboratory = Laboratory::new(devices());
    let (mut machine, host) = laboratory.boot();
    let pins = machine.find(Node::ROOT, "PINS").unwrap();
    service_interrupt(&mut machine, host, pins, 0x1234_5678).unwrap();
    assert_eq!(mark(&machine), 0x1234_5678);
    let bare = machine.find(Node::ROOT, "BARE").unwrap();
    assert_eq!(
        service_interrupt(&mut machine, host, bare, 1),
        Err(Error::UndefinedName)
    );
    assert_eq!(
        service_pin(&mut machine, host, bare, 1, Trigger::Edge),
        Err(Error::UndefinedName)
    );
}
