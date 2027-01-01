// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the values exchanged between the host and the machine.

use acpi::bytecode::assembly::{Buffer, Package as Listing, Term};
use acpi::bytecode::operation::{Argument as Place, Operation};
use acpi::bytecode::token::Token::{Argument, Local};
use acpi::foundation::error::Error;
use acpi::foundation::name::Segment;
use acpi::foundation::writer::Writer;
use acpi::machine::namespace::Node;
use acpi::machine::object::{Object, ObjectType, Package};
use acpi::machine::state::Machine;

use crate::machine::host::Simulator;
use crate::{
    Laboratory, assemble, codes, compile, describe, evaluate, give, locate, method, name, path,
    run_with, runs, seal, store, used_memory,
};

#[test]
fn every_kind_of_argument_arrives() {
    let mut laboratory = Laboratory::new((
        method("ECHO", 1, give(Argument(0))),
        method("KIND", 1, give(Operation::ObjectType.of((Argument(0),)))),
        Operation::Device.of(("DEV0", ())),
    ));
    let (mut machine, host) = laboratory.boot();
    let device = machine.find(Node::ROOT, "DEV0").unwrap();
    let inner = [Object::from(1), Object::from("two")];
    let nested = [
        Object::from(&inner[..]),
        Object::from(&[3_u8][..]),
        Object::Uninitialized,
    ];
    let arguments = [
        (Object::from(5), "0x5", "0x1"),
        (Object::from("text"), "\"text\"", "0x2"),
        (Object::from(&[1_u8, 2][..]), "Buffer([01, 02])", "0x3"),
        (
            Object::from(&nested[..]),
            "Package[Package[0x1, \"two\"], Buffer([03]), Uninitialized]",
            "0x4",
        ),
        (Object::from(device), "", "0x6"),
    ];
    for (argument, expected, kind) in arguments {
        if !expected.is_empty() {
            assert_eq!(
                describe(machine.call(host, Node::ROOT, "ECHO", &[argument])),
                expected
            );
        }
        assert_eq!(
            describe(machine.call(host, Node::ROOT, "KIND", &[argument])),
            kind
        );
    }
    let echoed = machine
        .call(host, Node::ROOT, "ECHO", &[device.into()])
        .unwrap();
    assert_eq!(echoed.node(), Ok(device));
}

#[test]
fn accessors_check_the_type() {
    let object = Object::from(5);
    assert_eq!(object.integer(), Ok(5));
    assert_eq!(object.text().unwrap_err(), Error::UnexpectedType);
    assert_eq!(object.buffer().unwrap_err(), Error::UnexpectedType);
    assert_eq!(object.package().unwrap_err(), Error::UnexpectedType);
    assert_eq!(object.node().unwrap_err(), Error::UnexpectedType);
    assert_eq!(
        Object::Uninitialized.integer(),
        Err(Error::UninitializedValue)
    );
    let elements = [Object::from(1), Object::from("two")];
    let package = Package::new(&elements);
    assert_eq!(package.length(), 2);
    assert!(!package.is_empty());
    assert!(!Package::new(&elements[..1]).is_empty());
    assert!(Package::new(&[]).is_empty());
    assert_eq!(package.element(0).unwrap().integer(), Ok(1));
    assert_eq!(package.element(2).unwrap_err(), Error::IndexOutOfBounds);
    assert_eq!(package.iter().len(), 2);
}

#[test]
fn references_can_be_followed() {
    let body = |index: u64| {
        (
            name("PACK", Listing((7_u64, Buffer(&[8, 9])))),
            give(Operation::Index.of((path("PACK"), index))),
        )
    };
    assert_eq!(evaluate(body(0)), "Reference(0x7)");
    assert_eq!(evaluate(body(1)), "Reference(Buffer([08, 09]))");
    assert_eq!(
        evaluate(give(Operation::Index.of((Buffer(&[4, 5]), 1_u64)))),
        "Reference(0x5)"
    );
    let body = (
        store(3_u64, Local(0)),
        give(Operation::ReferenceOf.of((Local(0),))),
    );
    assert_eq!(evaluate(body), "Reference(0x3)");
}

#[test]
fn self_referencing_packages_print_in_bounded_space() {
    let link = |index: u64| {
        store(
            Operation::Index.of((path("PACK"), 0_u64)),
            Operation::Index.of((path("PACK"), index)),
        )
    };
    let links: Vec<_> = (0..200).map(link).collect();
    let body = (
        name("PACK", Operation::Package.of((200_u8,))),
        store(
            Operation::ReferenceOf.of(("PACK",)),
            Operation::Index.of((path("PACK"), 0_u64)),
        ),
        links.as_slice(),
        give(path("PACK")),
    );
    assert!(evaluate(body).len() < 1 << 20);
}

#[test]
fn objects_are_equal_by_content() {
    let elements = [Object::from(1), Object::from("two"), Object::Uninitialized];
    let mut laboratory = Laboratory::new((
        name("PACK", Listing((1_u8, "two", path("GONE")))),
        name("DATA", Buffer(&[1, 2])),
        method("LINK", 1, give(Operation::ReferenceOf.of((Argument(0),)))),
    ));
    let (machine, _) = laboratory.boot();
    let object = |path| {
        machine
            .object(machine.find(Node::ROOT, path).unwrap())
            .unwrap()
    };
    assert_eq!(object("PACK"), Object::from(elements.as_slice()));
    assert_eq!(object("PACK"), object("PACK"));
    assert_eq!(object("DATA"), Object::Buffer(&[1, 2]));
    assert_ne!(object("PACK"), Object::from(&elements[..2]));
    assert_ne!(object("DATA"), Object::Buffer(&[1, 3]));
    assert_ne!(object("DATA"), object("PACK"));
    let link = machine.find(Node::ROOT, "LINK").unwrap();
    assert_eq!(object("LINK"), Object::Node(link));
    assert_eq!(Object::Node(Node::ROOT), Object::Node(Node::ROOT));
    assert_ne!(Object::from(1), Object::from("1"));
}

#[test]
fn self_containing_packages_compare_in_bounded_time() {
    let inner = || Operation::Index.of((path("PACK"), 0_u64));
    let link = |index: u64| {
        let element = Operation::Index.of((Operation::Dereference.of((inner(),)), index));
        store(inner(), element)
    };
    let links: Vec<_> = (0..200).map(link).collect();
    let terms = || {
        (
            name("PACK", Listing((Operation::Package.of((200_u8,)),))),
            method("MAIN", 0, (links.as_slice(), give(path("PACK")))),
        )
    };
    let (mut first, mut second) = (Laboratory::new(terms()), Laboratory::new(terms()));
    let (mut machine, host) = first.boot();
    let object = machine.call(host, Node::ROOT, "MAIN", &[]).unwrap();
    let (mut machine, host) = second.boot();
    let other = machine.call(host, Node::ROOT, "MAIN", &[]).unwrap();
    assert!(format!("{object:?}").contains("Reference(Package[Reference(Package["));
    assert_eq!(object, object);
    assert_eq!(object.package(), object.package());
    assert_ne!(object, other);
}

#[test]
fn excessive_nesting_of_arguments_is_refused() {
    let mut laboratory = Laboratory::new(method("ECHO", 1, give(Argument(0))));
    let (mut machine, host) = laboratory.boot();
    let innermost = [Object::from(1)];
    let mut levels: Vec<Box<[Object<'_>; 1]>> = vec![Box::new(innermost)];
    for _ in 0..20 {
        let previous: &'static [Object<'_>; 1] = Box::leak(levels.pop().unwrap());
        levels.push(Box::new([Object::from(&previous[..])]));
    }
    let outcome = machine.call(host, Node::ROOT, "ECHO", &[Object::from(&levels[0][..])]);
    assert_eq!(outcome.unwrap_err(), Error::ValueOutOfRange);
    let mut echo = |depth| {
        let mut outcome = None;
        nested(depth, Object::Integer(1), &mut |object| {
            outcome = Some(machine.call(host, Node::ROOT, "ECHO", &[object]).err());
        });
        outcome.unwrap()
    };
    assert_eq!(echo(16), None);
    assert_eq!(echo(17), Some(Error::ValueOutOfRange));
}

#[test]
fn aliases_lead_to_what_they_stand_for() {
    let mut laboratory = Laboratory::from_source(
        "Name (NUMB, 5)
        Alias (NUMB, OTHR)
        Alias (OTHR, LAST)
        Method (KIND, 1) {Return (Package () {ObjectType (Arg0), DerefOf (Arg0) + 1})}
        Method (COPY, 1) {CopyObject (\"new\", Arg0) Return (Package () {NUMB, OTHR, LAST})}",
    );
    let (mut machine, host) = laboratory.boot();
    let last = Some(Segment::parse("LAST").unwrap());
    let mut children = machine.children(Node::ROOT);
    let node = Object::Node(children.find(|node| machine.name(*node) == last).unwrap());
    let mut call = |name| describe(machine.call(host, Node::ROOT, name, &[node]));
    assert_eq!(call("KIND"), "Package[0x1, 0x6]");
    assert_eq!(call("COPY"), "Package[\"new\", \"new\", \"new\"]");
}

#[test]
fn hosts_define_and_write_objects() {
    let mut laboratory =
        Laboratory::new((name("NUMB", 1_u64), method("READ", 0, give(path("MINE")))));
    let (mut machine, host) = laboratory.boot();
    let mine = machine
        .define(Node::ROOT, "MINE", &Object::from("hello"))
        .unwrap();
    assert_eq!(
        machine.define(Node::ROOT, "MINE", &Object::from(1)),
        Err(Error::DuplicateName)
    );
    assert_eq!(
        machine.define(Node::ROOT, "\\GONE.MINE", &Object::from(1)),
        Err(Error::UndefinedName)
    );
    assert_eq!(
        describe(machine.call(host, Node::ROOT, "READ", &[])),
        "\"hello\""
    );
    machine
        .write(host, mine, &Object::from(&[0x41_u8, 0x42][..]))
        .unwrap();
    assert_eq!(
        describe(machine.call(host, Node::ROOT, "READ", &[])),
        "\"41 42\""
    );
    assert_eq!(
        machine.write(host, mine, &Object::Uninitialized),
        Err(Error::UninitializedValue)
    );
    assert_eq!(machine.object(mine), Ok(Object::from("41 42")));
    let method = machine.find(Node::ROOT, "READ").unwrap();
    assert_eq!(
        machine.write(host, method, &Object::from(1)),
        Err(Error::UnexpectedType)
    );
    assert_eq!(machine.kind(method), Ok(ObjectType::Method));
    machine.remove(mine).unwrap();
    assert_eq!(
        describe(machine.call(host, Node::ROOT, "READ", &[])),
        "UndefinedName"
    );
    assert_eq!(machine.remove(Node::ROOT), Err(Error::UnexpectedType));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        ObjectType: u8 {
            Uninitialized = 0,
            Integer = 1,
            String = 2,
            Buffer = 3,
            Package = 4,
            FieldUnit = 5,
            Device = 6,
            Event = 7,
            Method = 8,
            Mutex = 9,
            OperationRegion = 10,
            PowerResource = 11,
            Processor = 12,
            ThermalZone = 13,
            BufferField = 14,
            DefinitionHandle = 15,
            Debug = 16,
        }
    }
}

#[test]
fn every_type_has_a_number_and_a_description() {
    let terms = "Name (NUMB, 1)
        Name (TEXT, \"abc\")
        Name (DATA, Buffer () {1})
        Name (PACK, Package () {1})
        OperationRegion (REGI, SystemIO, 0, 1)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 8}
        Device (DEV0) {}
        Event (EVNT)
        Method (MTHD, 1) {}
        Mutex (LOCK)
        PowerResource (POWR, 0, 0) {}
        Processor (CPU0, 0, 0, 0) {}
        ThermalZone (ZONE) {}
        CreateByteField (DATA, 0, PART)
        Name (HAND, 0)
        Method (KIND, 1) {Return (ObjectType (Arg0))}
        Method (TELL, 1) {Return (Concatenate (\"\", Arg0))}";
    let mut laboratory = Laboratory::from_source(terms);
    let (mut machine, host) = laboratory.boot();
    let table = seal(*b"SSDT", 2, &compile("Name (NEWS, 1)"));
    let definition = machine.load(host, &table).unwrap();
    let hand = machine.find(Node::ROOT, "HAND").unwrap();
    machine.remove(hand).unwrap();
    let handle = Object::Definition(definition);
    assert_eq!(format!("{handle:?}"), format!("{definition:?}"));
    let hand = machine.define(Node::ROOT, "HAND", &handle).unwrap();
    assert_eq!(machine.object(hand), Ok(handle));
    let expected = [
        ("NUMB", ObjectType::Integer, "0000000000000001"),
        ("TEXT", ObjectType::String, "abc"),
        ("DATA", ObjectType::Buffer, "01"),
        ("PACK", ObjectType::Package, "[Package]"),
        ("FLD0", ObjectType::FieldUnit, "0000000000000000"),
        ("DEV0", ObjectType::Device, "[Device]"),
        ("EVNT", ObjectType::Event, "[Event]"),
        ("MTHD", ObjectType::Method, "[Control Method]"),
        ("\\_OSI", ObjectType::Method, "[Control Method]"),
        ("LOCK", ObjectType::Mutex, "[Mutex]"),
        ("REGI", ObjectType::OperationRegion, "[Operation Region]"),
        ("POWR", ObjectType::PowerResource, "[Power Resource]"),
        ("CPU0", ObjectType::Processor, "[Processor]"),
        ("ZONE", ObjectType::ThermalZone, "[Thermal Zone]"),
        ("PART", ObjectType::BufferField, "0000000000000001"),
        ("HAND", ObjectType::DefinitionHandle, "FFFFFFFFFFFFFFFF"),
    ];
    for (name, kind, description) in expected {
        let node = machine.find(Node::ROOT, name).unwrap();
        assert_eq!(machine.kind(node), Ok(kind), "{name}");
        let argument = [Object::Node(node)];
        let number = machine.call(host, Node::ROOT, "KIND", &argument);
        assert_eq!(number, Ok(Object::Integer(u8::from(kind).into())), "{name}");
        let text = describe(machine.call(host, Node::ROOT, "TELL", &argument));
        assert_eq!(text, format!("\"{description}\""), "{name}");
    }
}

#[test]
fn references_belong_to_their_machine() {
    let terms = "Name (PACK, Package () {1, 2, 1})
        Method (LINK, 1) {Return (PACK [Arg0])}
        Method (SHOW, 1) {Return (DerefOf (Arg0))}";
    let mut laboratories = [
        Laboratory::from_source(terms),
        Laboratory::from_source(terms),
    ];
    let [first, second] = &mut laboratories;
    let ((mut machine, host), (mut other, other_host)) = (first.boot(), second.boot());
    let link = |machine: &mut Machine<'_>, host: &mut Simulator, index| {
        let object = machine.call(host, Node::ROOT, "LINK", &[Object::Integer(index)]);
        let Ok(Object::Reference(reference)) = object else {
            panic!("this is no reference");
        };
        format!(
            "{reference:?} {:?} {}",
            reference.target(),
            reference == reference
        )
    };
    assert_eq!(link(&mut machine, host, 1), "Reference(0x2) 0x2 true");
    let reference = machine
        .call(host, Node::ROOT, "LINK", &[Object::Integer(0)])
        .unwrap();
    let equal = other
        .call(other_host, Node::ROOT, "LINK", &[Object::Integer(2)])
        .unwrap();
    assert_eq!(reference, equal);
    let different = other
        .call(other_host, Node::ROOT, "LINK", &[Object::Integer(1)])
        .unwrap();
    assert_ne!(reference, different);
    let outcome = other.call(other_host, Node::ROOT, "SHOW", &[reference]);
    assert_eq!(outcome, Err(Error::UnexpectedType));
}

#[test]
fn copies_are_deep() {
    runs! {
        "Local0 = Package () {Package () {Package () {1}, 2, Package () {}}, Package () {3}}
        Local1 = Local0
        DerefOf (DerefOf (Local1 [0]) [0]) [0] = 7
        DerefOf (Local1 [1]) [0] = 8
        Local2 = Package (2) {}
        Local2 [0] = Local0
        Local2 [1] = Local1
        Return (Local2)" => {
            "Package[Package[Package[Package[0x1], 0x2, Package[]], Package[0x3]], \
            Package[Package[Package[0x7], 0x2, Package[]], Package[0x8]]]"
        },
    }
}

#[test]
fn supplied_packages_are_objects() {
    let elements = [Object::Integer(1), Object::from("two")];
    let package = Package::new(&elements);
    assert_eq!(package, package);
    assert_eq!(package, Package::new(&elements.clone()));
    assert_ne!(package, Package::new(&elements[..1]));
    assert_eq!(format!("{package:?}"), "Package[0x1, \"two\"]");
}

fn nested<Answer>(
    depth: usize,
    object: Object<'_>,
    answer: &mut dyn FnMut(Object<'_>) -> Answer,
) -> Answer {
    if depth == 0 {
        return answer(object);
    }
    nested(depth - 1, Object::Package(Package::new(&[object])), answer)
}

#[test]
fn depth_and_width_are_limited_when_objects_are_compared() {
    let are_equal = |depth| {
        nested(depth, Object::Integer(1), &mut |left| {
            nested(depth, Object::Integer(1), &mut |right| left == right)
        })
    };
    assert!(are_equal(16));
    assert!(!are_equal(17));
    assert!(!are_equal(1000));
    let text = nested(1000, Object::Integer(1), &mut |object| {
        format!("{object:?}")
    });
    assert_eq!(
        text,
        format!("{}...{}", "Package[".repeat(16), "]".repeat(16))
    );
    let (wide, same) = (
        vec![Object::Integer(1); ENOUGH + 1],
        vec![Object::Integer(1); ENOUGH + 1],
    );
    assert_eq!(Package::new(&wide), Package::new(&wide));
    assert_ne!(Package::new(&wide), Package::new(&same));
    assert_eq!(Package::new(&wide[1..]), Package::new(&same[1..]));
}

const ENOUGH: usize = 0xFFFF - 1;

#[test]
fn descriptions_and_code_are_limited_too() {
    let wide = vec![Object::Integer(1); ENOUGH + 1];
    let describe = |object: Object<'_>| format!("{object:?}");
    let ones = "0x1, ".repeat(ENOUGH);
    let exact = format!("Package[{}]", ones.trim_end_matches(", "));
    assert_eq!(describe(Object::from(&wide[1..])), exact);
    assert_eq!(
        describe(Object::from(&wide[..])),
        format!("Package[{ones}...]")
    );
    let assembled = assemble(name("WIDE", Object::from(&wide[1..]))).split_off(5);
    assert_eq!(
        assembled[..8],
        [0x13, 0x84, 0x00, 0x10, 0x0B, 0xFE, 0xFF, 0x01]
    );
    assert_eq!(assembled.len(), ENOUGH + 7);
    let mut measure = Writer::measuring();
    let refused = Object::from(&wide[..]).assemble(Place::Term, &mut measure);
    assert_eq!(refused, Err(Error::ValueOutOfRange));
    let text = "A".repeat(0x1_0000);
    let shown = |length: usize| describe(Object::from(&text[..length]));
    assert_eq!(shown(ENOUGH), format!("\"{}\"", &text[..ENOUGH]));
    assert_eq!(shown(ENOUGH + 1), format!("\"{}\"...", &text[..ENOUGH]));
    let two = [
        Object::from(&text[..ENOUGH - 5]),
        Object::from("ABCDEF"),
        Object::Integer(2),
    ];
    let expected = format!("Package[\"{}\", \"ABC\"..., ...]", &text[..ENOUGH - 5]);
    assert_eq!(describe(Object::from(&two[..])), expected);
}

#[test]
fn descriptions_end_at_the_same_depth_everywhere() {
    let nest = |depth| format!("{}7{}", "Package () {".repeat(depth), "}".repeat(depth));
    let shown = |depth| format!("{}...{}", "Package[".repeat(depth), "]".repeat(depth));
    let deep = format!("Name (PACK, {})", nest(20));
    for (body, expected) in [
        ("Return (PACK)", shown(16)),
        (
            "Local0 = PACK Return (RefOf (Local0))",
            format!("Reference({})", shown(15)),
        ),
        (
            "Local0 = PACK Local1 = Package (1) {} Local1 [0] = RefOf (Local0) Return (Local1)",
            format!("Package[Reference({})]", shown(14)),
        ),
    ] {
        assert_eq!(run_with(&deep, body), expected, "{body}");
    }
    let exact = format!("Name (PACK, {})", nest(16));
    let complete = format!("{}0x7{}", "Package[".repeat(16), "]".repeat(16));
    assert_eq!(run_with(&exact, "Return (PACK)"), complete);
}

#[test]
fn references_are_compared_step_by_step() {
    let terms = "Method (MAKE, 1) {
            Local0 = Package () {1}
            While (Arg0--) {
                Local1 = Package (1) {}
                Local1 [0] = Local0 [0]
                Local0 = Local1
            }
            Return (Local0)
        }
        Method (LINK, 1) {Local0 = MAKE (Arg0) Return (Local0 [0])}
        Method (WIDE, 1) {
            Local0 = Package (Arg0) {}
            Local0 [Arg0 - 1] = RefOf (Arg0)
            Return (Local0)
        }
        Method (PAIR) {
            Local0 = Package () {1, 2}
            Local1 = Package (2) {}
            Local1 [0] = Local0 [0]
            Local1 [1] = Local0 [1]
            Return (Local1)
        }
        Name (ONEE, Package () {1})
        Name (TWOO, Package () {2})";
    let mut laboratories = [
        Laboratory::from_source(terms),
        Laboratory::from_source(terms),
    ];
    for laboratory in &mut laboratories {
        laboratory.memory = used_memory(1 << 22);
    }
    let [first, second] = &mut laboratories;
    let ((mut machine, host), (mut other, other_host)) = (first.boot(), second.boot());
    let mut are_equal = |method, arguments: &[Object<'_>]| {
        let left = machine.call(host, Node::ROOT, method, arguments).unwrap();
        let right = other
            .call(other_host, Node::ROOT, method, arguments)
            .unwrap();
        assert_eq!(left, left);
        left == right
    };
    let number = Object::Integer;
    assert!(are_equal("MAKE", &[number(16)]));
    assert!(!are_equal("MAKE", &[number(17)]));
    assert!(are_equal("LINK", &[number(16)]));
    assert!(!are_equal("LINK", &[number(17)]));
    assert!(!are_equal("LINK", &[number(40)]));
    let enough = u64::try_from(ENOUGH).unwrap();
    assert!(are_equal("WIDE", &[number(enough - 1)]));
    assert!(!are_equal("WIDE", &[number(enough)]));
    let pair = machine.call(host, Node::ROOT, "PAIR", &[]).unwrap();
    let pair = pair.package().unwrap();
    assert_eq!(pair.get(0), pair.get(0));
    assert_ne!(pair.get(0), pair.get(1));
    let package = |name| machine.object(locate(&machine, name)).unwrap();
    assert_ne!(package("ONEE"), package("TWOO"));
}

#[test]
fn deep_packages_equal_themselves() {
    let deep = "Package () {".repeat(20) + "5" + &"}".repeat(20);
    let mut laboratory = Laboratory::from_source(&format!("Name (DEEP, {deep})"));
    let (machine, _) = laboratory.boot();
    let object = machine.object(locate(&machine, "DEEP")).unwrap();
    assert_eq!(object, object);
}
