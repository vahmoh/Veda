// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of declarations: every parameter can be read back without running anything.

use acpi::bytecode::assembly::{Buffer, Term};
use acpi::bytecode::attribute::{AccessAttribute, AccessType, MethodFlags, UpdateRule};
use acpi::bytecode::decoder::{Decoder, Event, FRAME_SIZE};
use acpi::bytecode::field::FieldEntry::{Access, Descriptor, Gap};
use acpi::bytecode::operation::Operation;
use acpi::foundation::address::AddressSpace;
use acpi::foundation::reader::Reader;
use acpi::language::document::program::Program;
use acpi::machine::declaration::{Declaration, Field};
use acpi::machine::namespace::Node;
use acpi::machine::object::ObjectType;
use acpi::machine::state::Machine;

use crate::{Laboratory, block, flags, name, path, print, region, unit, used_memory, write};

const RULE: UpdateRule = UpdateRule::WriteAsOnes;
const METHOD: MethodFlags = MethodFlags {
    arguments: 3,
    is_serialized: true,
    level: 5,
};

fn node(machine: &Machine<'_>, name: &str) -> Node {
    machine.find(Node::ROOT, name).unwrap()
}

fn assert_declarations(code: impl Term, expected: &[(&str, Declaration<'_>)]) {
    let mut laboratory = Laboratory::new(code);
    let (machine, host) = laboratory.boot();
    assert_eq!(host.faults, []);
    for (name, declaration) in expected {
        let found = machine.declaration(node(&machine, name));
        assert_eq!(found, Ok(*declaration), "{name}");
    }
}

#[test]
fn objects_remember_their_parameters() {
    let code = (
        name("DATA", Buffer(&[0; 8])),
        Operation::Device.of(("DEV0", ())),
        Operation::Event.of(("EVNT",)),
        Operation::Mutex.of(("LOCK", 7_u8)),
        Operation::PowerResource.of(("PWR0", 3_u8, 0x1234_u16, ())),
        Operation::Processor.of(("CPU0", 9_u8, 0x410_u32, 6_u8, ())),
        Operation::ThermalZone.of(("ZONE", ())),
        Operation::Method.of(("METH", METHOD, ())),
        Operation::CreateWordField.of((path("DATA"), 2_u64, "WORD")),
        Operation::CreateField.of((path("DATA"), 3_u64, 5_u64, "BITS")),
        region("REGI", AddressSpace::SystemPort, 0x80, 0x10),
    );
    let power = Declaration::PowerResource {
        level: 3,
        order: 0x1234,
    };
    let processor = Declaration::Processor {
        identifier: 9,
        address: 0x410,
        length: 6,
    };
    let word = Declaration::BufferField {
        offset: 16,
        bits: 16,
        is_slice: false,
    };
    let slice = Declaration::BufferField {
        offset: 3,
        bits: 5,
        is_slice: true,
    };
    let region = Declaration::Region {
        space: AddressSpace::SystemPort,
        address: 0x80,
        length: 0x10,
    };
    let interfaces = MethodFlags {
        arguments: 1,
        ..MethodFlags::default()
    };
    assert_declarations(
        code,
        &[
            ("DATA", Declaration::Data(ObjectType::Buffer)),
            ("DEV0", Declaration::Device),
            ("EVNT", Declaration::Event),
            ("LOCK", Declaration::Mutex { level: 7 }),
            ("PWR0", power),
            ("CPU0", processor),
            ("ZONE", Declaration::ThermalZone),
            ("METH", Declaration::Method(METHOD)),
            ("WORD", word),
            ("BITS", slice),
            ("REGI", region),
            ("_OSI", Declaration::Method(interfaces)),
        ],
    );
}

#[test]
fn fields_remember_where_they_live() {
    let bytes = flags(AccessType::Byte, false, UpdateRule::Preserve);
    let connected = (
        Descriptor(&[1, 2, 3]),
        Access {
            kind: AccessType::Buffer,
            attribute: AccessAttribute::Bytes,
            length: 9,
        },
        unit("WIRE", 8),
    );
    let buffers = flags(AccessType::Buffer, false, UpdateRule::Preserve);
    let words = flags(AccessType::Word, true, RULE);
    let mut laboratory = Laboratory::new((
        region("REGI", AddressSpace::SystemPort, 0x80, 0x10),
        Operation::Field.of(("REGI", words, (Gap { bits: 4 }, unit("FLD0", 12)))),
        Operation::BankField.of(("REGI", "FLD0", 5_u64, bytes, unit("BANK", 8))),
        Operation::IndexField.of(("FLD0", "BANK", bytes, unit("INDE", 8))),
        region("SERI", AddressSpace::GenericSerialBus, 0, 0x100),
        Operation::Field.of(("SERI", buffers, connected)),
    ));
    let (machine, host) = laboratory.boot();
    assert_eq!(host.faults, []);
    let field = |name: &str| match machine.declaration(node(&machine, name)) {
        Ok(Declaration::Field(field)) => field,
        other => panic!("{other:?}"),
    };
    let region = Some(node(&machine, "REGI"));
    let expected = Field {
        region,
        offset: 4,
        bits: 12,
        access: AccessType::Word,
        is_locked: true,
        update: RULE,
        attribute: AccessAttribute::Normal,
        access_length: 0,
        bank: None,
        connection: None,
    };
    assert_eq!(field("FLD0"), expected);
    assert_eq!(
        (field("BANK").region, field("BANK").bank),
        (region, Some(5))
    );
    assert_eq!((field("INDE").region, field("INDE").bank), (None, None));
    let wire = field("WIRE");
    assert_eq!(wire.connection, Some(&[1, 2, 3][..]));
    assert_eq!(wire.attribute, AccessAttribute::Bytes);
    assert_eq!(wire.access_length, 9);
}

#[test]
fn aliases_name_their_target() {
    let mut laboratory =
        Laboratory::new((name("DATA", 1_u8), Operation::Alias.of(("DATA", "SAME"))));
    let (machine, _) = laboratory.boot();
    let alias = machine
        .children(Node::ROOT)
        .find(|child| machine.path(*child).to_string() == "\\SAME")
        .unwrap();
    let target = node(&machine, "DATA");
    assert_eq!(machine.declaration(alias), Ok(Declaration::Alias(target)));
    assert_eq!(node(&machine, "SAME"), target);
}

#[test]
fn loaded_code_is_decoded_with_the_names_of_its_machine() {
    let mut laboratory = Laboratory::from_source(
        "Method (HELP, 1) {}
        Device (DEV0) {
            Method (HELP, 2) {}
            Device (DEV1) {
                Method (MAIN) {^^HELP (1, 2) ^^^HELP (3) HELP (4, 5) \\HELP (6)}
            }
        }",
    );
    let code = laboratory.tables[0][36..].to_vec();
    let (machine, _) = laboratory.boot();
    let mut frames = [0; 8 * FRAME_SIZE];
    let mut decoder = Decoder::new(&Reader::new(&code), &mut frames);
    let mut calls = Vec::new();
    while let Some(event) = decoder.next(&machine).unwrap() {
        if let Event::BeginCall { method, arguments } = event {
            calls.push(format!("{method}/{arguments}"));
        }
    }
    assert_eq!(calls, ["^^HELP/2", "^^^HELP/1", "HELP/2", "\\HELP/1"]);
}

#[test]
fn programs_live_among_the_names_of_a_machine() {
    let mut laboratory = Laboratory::from_source(
        "Method (HELP, 1) {}
        Device (DEV0) {Method (HELP, 2) {} Device (DEV1) {}}",
    );
    let (machine, _) = laboratory.boot();
    let source = block(
        "Scope (\\DEV0.DEV1) {
            Method (MAIN) {^^HELP (1, 2) ^^^HELP (3) HELP (4, 5) \\HELP (6)}
        }",
    );
    let mut memory = used_memory(1 << 16);
    let program = Program::parse(&source, &machine, &mut memory).unwrap();
    let text = print(&write(&program), &machine);
    for call in ["^^HELP (1, 2)", "^^^HELP (3)", "HELP (4, 5)", "\\HELP (6)"] {
        assert!(text.contains(call), "{call} in {text}");
    }
}
