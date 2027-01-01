// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of queries: typed answers by name, absent objects, inheritance and failing methods.

use acpi::Error;
use acpi::bytecode::assembly::Package;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::device::Device;
use acpi::foundation::list::List;
use acpi::foundation::name::Segment;
use acpi::machine::object::Object;

use crate::{Laboratory, compile, device, give, locate, method, name, store, used_memory};

fn segment(name: &str) -> Segment {
    Segment::parse(name).unwrap()
}

#[test]
fn answers_are_typed_and_optional() {
    let mut laboratory = Laboratory::new(device(
        "DEV0",
        (
            name("_ADR", 5_u8),
            method("_TST", 1, give(Token::Argument(0))),
            method("FAIL", 0, give(Operation::Divide.of((1_u8, 0_u8, (), ())))),
        ),
    ));
    let (mut machine, host) = laboratory.boot();
    let node = locate(&machine, "DEV0");
    assert_eq!(
        machine.query(host, node, segment("_ADR"), &[]),
        Ok(Some(5_u32))
    );
    assert_eq!(
        machine.query::<u32>(host, node, segment("_HID"), &[]),
        Ok(None)
    );
    let argument = [Object::Integer(7)];
    assert_eq!(
        machine.query(host, node, segment("_TST"), &argument),
        Ok(Some(7_u8))
    );
    let failure = machine.query::<u32>(host, node, segment("FAIL"), &[]);
    assert_eq!(failure, Err(Error::DivisionByZero));
    let wrong = machine.query::<&[u8]>(host, node, segment("_ADR"), &[]);
    assert_eq!(wrong, Err(Error::UnexpectedType));
    assert_eq!(Device::new(node).node(), node);
}

#[test]
fn references_answer_with_what_they_lead_to() {
    let mut laboratory = Laboratory::from_source(
        "Name (DATA, Buffer () {1, 2, 3})
        Name (NUMB, 7)
        Alias (NUMB, SAME)
        Device (DEV1) {}
        Device (DEV0) {
            Name (_ADR, 0)
            Method (AAAA) {Return (RefOf (DATA))}
            Method (BBBB) {Return (RefOf (NUMB))}
            Method (CCCC) {Return (RefOf (SAME))}
            Method (DDDD) {Return (RefOf (DEV1))}
            Method (EEEE) {Local0 = 8 Return (RefOf (Local0))}
            Method (FFFF) {Return (Package () {9}[0])}
        }",
    );
    let (mut machine, host) = laboratory.boot();
    let node = locate(&machine, "DEV0");
    let bytes = machine.query::<&[u8]>(host, node, segment("AAAA"), &[]);
    assert_eq!(bytes, Ok(Some(&[1, 2, 3][..])));
    for (name, number) in [("BBBB", 7), ("CCCC", 7), ("EEEE", 8), ("FFFF", 9)] {
        let answer = machine.query::<u32>(host, node, segment(name), &[]);
        assert_eq!(answer, Ok(Some(number)), "{name}");
    }
    let device = machine.query::<u32>(host, node, segment("DDDD"), &[]);
    assert_eq!(device, Err(Error::UnexpectedType));
    let target = locate(&machine, "DEV1");
    let device = machine.query::<acpi::machine::shape::Named<'_>>(host, node, segment("DDDD"), &[]);
    assert_eq!(device, Ok(Some(acpi::machine::shape::Named::Node(target))));
    assert_eq!(host.faults, []);
}

#[test]
fn short_fields_deliver_their_bytes() {
    let terms = "Device (DEV0) {
        Name (_ADR, 0)
        OperationRegion (REGI, SystemMemory, 0x100, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 64}
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD1, 24}
    }";
    let bytes = [1, 2, 3, 4, 5, 6, 7, 8];
    for (revision, name, expected) in [
        (2, "FLD0", &bytes[..]),
        (1, "FLD0", &bytes),
        (2, "FLD1", &[1, 2, 3, 0, 0, 0, 0, 0]),
        (1, "FLD1", &[1, 2, 3, 0]),
    ] {
        let mut laboratory = Laboratory::from_code(revision, &compile(terms));
        laboratory.memory = used_memory(1 << 14);
        laboratory.host.store(0x100, &bytes);
        let (mut machine, host) = laboratory.boot();
        let node = locate(&machine, "DEV0");
        for _ in 0..500 {
            let answer = machine.query::<List<'_, u8>>(host, node, segment(name), &[]);
            let bytes: Vec<_> = answer.unwrap().unwrap().iter().flatten().collect();
            assert_eq!(bytes, expected, "{name} {revision}");
        }
        let number = machine.query::<u32>(host, node, segment(name), &[]);
        let start = u32::from_le_bytes([1, 2, 3, expected[3]]);
        let is_clipped = expected.len() == 8 && expected[7] != 0;
        let expected = if is_clipped { u32::MAX } else { start };
        assert_eq!(number, Ok(Some(expected)), "{name} {revision}");
    }
}

#[test]
fn some_answers_come_from_ancestors() {
    let inner = device("DEV1", device("DEV2", name("NEAR", 3_u8)));
    let mut laboratory = Laboratory::new(device("DEV0", (name("NEAR", 1_u8), inner)));
    let (mut machine, host) = laboratory.boot();
    let mut ask = |path: &str, name: &str| {
        let node = locate(&machine, path);
        machine.query_inherited::<u8>(host, node, segment(name))
    };
    assert_eq!(ask("DEV0", "NEAR"), Ok(Some(1)));
    assert_eq!(ask("DEV0.DEV1", "NEAR"), Ok(Some(1)));
    assert_eq!(ask("DEV0.DEV1.DEV2", "NEAR"), Ok(Some(3)));
    assert_eq!(ask("DEV0.DEV1.DEV2", "FAR"), Ok(None));
}

#[test]
fn references_lead_to_what_they_name() {
    let body = (
        store(Package((1_u8, 2_u8)), Token::Local(0)),
        give(Operation::ReferenceOf.of((Token::Local(0),))),
    );
    let mut laboratory = Laboratory::new(device("DEV0", method("LIST", 0, body)));
    let (mut machine, host) = laboratory.boot();
    let node = locate(&machine, "DEV0");
    let answer = machine.query::<Object<'_>>(host, node, segment("LIST"), &[]);
    let elements = [1, 2].map(Object::from);
    assert_eq!(answer, Ok(Some(Object::from(elements.as_slice()))));
}
