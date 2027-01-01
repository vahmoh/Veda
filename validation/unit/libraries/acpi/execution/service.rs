// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the requests to the operating system: notifications, interfaces, fatal errors.

use acpi::bytecode::assembly::{Invocation, Package};
use acpi::bytecode::operation::Operation;
use acpi::machine::namespace::Node;

use crate::{Laboratory, evaluate, give, method, name, path};

#[test]
fn notifications_name_their_device() {
    let terms = (
        Operation::Device.of(("\\_SB.DEV0", ())),
        name("LIST", Package((path("\\_SB.DEV0"),))),
        method(
            "MAIN",
            0,
            (
                Operation::Notify.of(("\\_SB.DEV0", 0x80_u64)),
                Operation::Notify.of((
                    Operation::Dereference.of((Operation::Index.of((path("LIST"), 0_u64)),)),
                    0x81_u64,
                )),
            ),
        ),
        method("FAIL", 0, Operation::Notify.of(("LIST", 0_u64))),
    );
    let mut laboratory = Laboratory::new(terms);
    let (mut machine, host) = laboratory.boot();
    machine.call(host, Node::ROOT, "MAIN", &[]).unwrap();
    let device = machine.find(Node::ROOT, "\\_SB.DEV0").unwrap();
    assert_eq!(host.notifications, [(device, 0x80), (device, 0x81)]);
    assert_eq!(laboratory.call("FAIL", &[]), "UnexpectedType");
}

#[test]
fn interfaces_are_answered_by_the_host() {
    let ask = |interface: &'static str| {
        evaluate(give(Invocation {
            method: path("_OSI"),
            arguments: (interface,),
        }))
    };
    assert_eq!(ask("Windows 2015"), "0xFFFFFFFFFFFFFFFF");
    assert_eq!(ask("Linux"), "0x0");
}

#[test]
fn the_system_identifies_itself() {
    assert_eq!(evaluate(give(path("_REV"))), "0x2");
    assert_eq!(evaluate(give(path("_OS"))), "\"Microsoft Windows NT\"");
}

#[test]
fn fatal_errors_and_breakpoints_reach_the_host() {
    let body = (
        Operation::Fatal.of((1_u8, 2_u32, 3_u64)),
        Operation::BreakPoint.of(()),
        Operation::NoOperation.of(()),
        give(1_u64),
    );
    let mut laboratory = Laboratory::new(method("MAIN", 0, body));
    assert_eq!(laboratory.call("MAIN", &[]), "0x1");
    assert_eq!(laboratory.host.journal, ["fatal 1 2 3", "breakpoint"]);
}

#[test]
fn the_timer_never_runs_backwards() {
    let body = give(Operation::LogicalLess.of((Operation::Timer.of(()), Operation::Timer.of(()))));
    assert_eq!(evaluate(body), "0xFFFFFFFFFFFFFFFF");
}
