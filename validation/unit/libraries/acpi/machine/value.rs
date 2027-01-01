// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the value cells through the objects they carry: extreme numbers survive every trip.

use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::{Argument, Local};
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;

use crate::{Laboratory, Randomness, give, method, store};

#[test]
fn integers_survive_every_trip() {
    let mut laboratory = Laboratory::new(method(
        "ECHO",
        1,
        (
            store(Argument(0), Local(0)),
            give(Operation::Add.of((Local(0), 0_u64))),
        ),
    ));
    let (mut machine, host) = laboratory.boot();
    let mut randomness = Randomness::new(7);
    let extremes = [
        0,
        1,
        u64::MAX,
        u64::MAX - 1,
        1 << 63,
        u32::MAX.into(),
        1 << 32,
    ];
    for value in extremes
        .into_iter()
        .chain((0..100).map(|_| randomness.next()))
    {
        let echoed = machine
            .call(host, Node::ROOT, "ECHO", &[Object::Integer(value)])
            .unwrap();
        assert_eq!(echoed.integer(), Ok(value));
    }
}
