// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of shapes: every typed reading of an object, the way back and all refusals.

use acpi::Error;
use acpi::bytecode::assembly::{Buffer, Package, Term};
use acpi::bytecode::operation::Argument;
use acpi::device::configuration::bridge::{ExpressRecord, RegisterUpdate};
use acpi::device::power::battery::{BatteryInformation, PowerUnit, Swapping};
use acpi::device::processor::idle::{IdleState, IdleStates};
use acpi::device::storage::drive::TaskFile;
use acpi::device::storage::floppy::{FloppyPresence, TapePresence};
use acpi::device::thermal::relation::ActiveRelation;
use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::foundation::identifier::{CompressedIdentifier, UniversallyUniqueIdentifier};
use acpi::foundation::list::List;
use acpi::foundation::text::{Text, WideText};
use acpi::foundation::writer::Writer;
use acpi::machine::object::Object;
use acpi::machine::sequence::Sequence;
use acpi::machine::shape::{Named, Shape};
use acpi::resource::descriptor::Descriptor;
use acpi::resource::template::Template;

use crate::{Laboratory, declares, device, locate, name, path, used_memory};

const REGISTER: GenericAddress = GenericAddress {
    space: AddressSpace::SystemPort,
    width: 8,
    offset: 0,
    access: AccessSize::Byte,
    address: 0x1810,
};

fn declare<'data>(value: &impl Shape<'data>) -> Result<Vec<u8>, Error> {
    let mut memory = used_memory(1 << 16);
    let mut writer = Writer::new(&mut memory);
    value.declare(&mut writer)?;
    Ok(writer.finish().to_vec())
}

#[test]
fn numbers_come_from_integers_and_short_buffers() {
    assert_eq!(Object::Integer(7).read(), Ok(7_u8));
    assert_eq!(Object::Integer(0x1_0000).read(), Ok(u16::MAX));
    assert_eq!(Object::Integer(2).read(), Ok(true));
    assert_eq!(Object::Buffer(&[5]).read(), Ok(5_u8));
    assert_eq!(Object::Buffer(&[0x34, 0x12]).read(), Ok(0x1234_u32));
    assert_eq!(
        Object::Buffer(&[1; 8]).read(),
        Ok(0x0101_0101_0101_0101_u64)
    );
    assert_eq!(
        Object::Buffer(&[]).read::<u32>(),
        Err(Error::UnexpectedType)
    );
    assert_eq!(
        Object::Buffer(&[1; 9]).read::<u32>(),
        Err(Error::UnexpectedType)
    );
    for (text, number) in [("12", 12), ("0x12", 0x12), ("0XfF", 0xFF), ("007", 7)] {
        assert_eq!(Object::from(text).read::<u32>(), Ok(number), "{text}");
    }
    for text in ["", "0x", "FF", "12 ", "18446744073709551616"] {
        let outcome = Object::from(text).read::<u32>();
        assert_eq!(outcome, Err(Error::UnexpectedType), "{text}");
    }
    assert_eq!(
        Object::Uninitialized.read::<u32>(),
        Err(Error::UninitializedValue)
    );
    assert_eq!(Object::Integer(1).read(), Ok(PowerUnit::Milliamperes));
    assert_eq!(declare(&PowerUnit::Milliamperes), Ok(vec![0x01]));
    assert_eq!(declare(&0x1234_u16), Ok(vec![0x0B, 0x34, 0x12]));
    assert_eq!(Object::from("anything").read(), Ok(()));
    assert_eq!(declare(&()), Ok(vec![0x00]));
}

#[test]
fn all_ones_mean_that_a_number_is_unknown() {
    assert_eq!(Object::Integer(5).read(), Ok(Some(5_u32)));
    assert_eq!(Object::Integer(0xFFFF_FFFF).read::<Option<u32>>(), Ok(None));
    assert_eq!(Object::Integer(u64::MAX).read::<Option<u32>>(), Ok(None));
    assert_eq!(
        declare(&None::<u32>),
        Ok(vec![0x0C, 0xFF, 0xFF, 0xFF, 0xFF])
    );
    assert_eq!(declare(&Some(0_u32)), Ok(vec![0x00]));
    assert_eq!(
        declare(&Some(u32::MAX - 1)),
        Ok(vec![0x0C, 0xFE, 0xFF, 0xFF, 0xFF])
    );
    for number in [u32::MAX.into(), 1 << 32, u64::MAX] {
        assert_eq!(declare(&Some(number)), Err(Error::ValueOutOfRange));
    }
}

#[test]
fn bytes_and_text_are_exchangeable() {
    let bytes = Object::Buffer(b"AB\0C");
    assert_eq!(bytes.read(), Ok(b"AB\0C".as_slice()));
    assert_eq!(bytes.read(), Ok(Text::from("AB")));
    assert_eq!(bytes.read(), Ok(Some(b"AB\0C".as_slice())));
    assert_eq!(Object::from("AB").read(), Ok(Text::from("AB")));
    assert_eq!(Object::from("AB").read(), Ok(b"AB".as_slice()));
    assert_eq!(Object::Integer(0).read(), Ok(Text::default()));
    let number = Object::Integer(1);
    assert_eq!(number.read::<Text<'_>>(), Err(Error::UnexpectedType));
    assert_eq!(number.read::<&[u8]>(), Err(Error::UnexpectedType));
    assert_eq!(number.read::<WideText<'_>>(), Err(Error::UnexpectedType));
    assert_eq!(number.read::<Option<&[u8]>>(), Ok(None));
    assert_eq!(declare(&None::<&[u8]>), Ok(vec![0x00]));
    assert_eq!(
        declare(&Some(b"A".as_slice())),
        Ok(vec![0x11, 0x03, 0x01, 0x41])
    );
    assert_eq!(declare(&b"A".as_slice()), Ok(vec![0x11, 0x03, 0x01, 0x41]));
    assert_eq!(declare(&Text::from("A")), Ok(vec![0x0D, 0x41, 0x00]));
    let wide = WideText::new(b"A\0B\0");
    assert_eq!(Object::Buffer(b"A\0B\0").read(), Ok(wide));
    assert_eq!(
        declare(&wide),
        Ok(vec![0x11, 0x07, 0x0A, 0x04, 0x41, 0, 0x42, 0])
    );
}

#[test]
fn identifiers_keep_their_exact_width() {
    let identifier = UniversallyUniqueIdentifier::new(0x0011_2233_4455_6677_8899_AABB_CCDD_EEFF);
    declares! {
        UniversallyUniqueIdentifier: identifier,
        CompressedIdentifier: CompressedIdentifier::parse("PNP0C0A").unwrap(),
    }
    let short = Object::Buffer(&[0; 15]).read::<UniversallyUniqueIdentifier>();
    assert_eq!(short, Err(Error::UnexpectedType));
    let number = Object::Integer(0x0A0C_D041).read();
    assert_eq!(number, Ok(CompressedIdentifier::parse("PNP0C0A").unwrap()));
}

#[test]
fn templates_and_registers_travel_as_buffers() {
    let descriptors = [Descriptor::EndDependent, Descriptor::Register(REGISTER)];
    declares! {
        Template<'_>: Template::new(&descriptors),
        GenericAddress: REGISTER,
    }
    let mut code = declare(&Template::new(&descriptors)).unwrap();
    let content = code.split_off(4);
    assert_eq!(Object::Buffer(&content).read(), Ok(REGISTER));
    let vacant = Object::Buffer(&[0x79, 0x00]).read::<GenericAddress>();
    assert_eq!(vacant, Err(Error::UnexpectedType));
    assert_eq!(
        Object::Integer(0).read::<GenericAddress>(),
        Err(Error::UnexpectedType)
    );
    assert_eq!(Object::Integer(0).read(), Ok(Template::default()));
    assert_eq!(
        Object::Integer(1).read::<Template<'_>>(),
        Err(Error::UnexpectedType)
    );
    let broken = Object::Buffer(&[0x38]).read::<GenericAddress>();
    assert_eq!(broken, Err(Error::UnexpectedEnd { position: 1 }));
}

#[test]
fn records_and_lists_travel_as_buffers() {
    let presence = FloppyPresence {
        drives: [1, 0, 0, 0],
        tape: TapePresence::NeverPresent,
    };
    declares! {
        FloppyPresence: presence,
    }
    assert_eq!(
        declare(&List::<u16>::new(&[1, 2])),
        Ok(vec![0x11, 0x07, 0x0A, 4, 1, 0, 2, 0])
    );
    assert_eq!(
        Object::Buffer(&[1, 0, 2, 0]).read(),
        Ok(List::<u16>::new(&[1, 2]))
    );
    let command = [1, 2, 3, 4, 5, 6, 7];
    let registers = Object::Buffer(&command).read::<TaskFile>().unwrap();
    let number = Object::Integer(0x0007_0605_0403_0201);
    assert_eq!(number.read(), Ok(registers));
    let short = Object::Buffer(&[0; 19]).read::<FloppyPresence>();
    assert_eq!(short, Err(Error::UnexpectedEnd { position: 16 }));
}

#[test]
fn names_are_nodes_when_read_and_paths_when_written() {
    let target = Named::Path(path("\\DEV0"));
    let mut laboratory = Laboratory::new((device("DEV0", ()), name("LIST", Package((target,)))));
    let (mut machine, host) = laboratory.boot();
    let node = locate(&machine, "DEV0");
    let list = locate(&machine, "LIST");
    let object = machine.evaluate(host, list, &[]).unwrap();
    let named: Sequence<'_, Named<'_>> = object.read().unwrap();
    assert_eq!(named.get(0), Some(Ok(Named::Node(node))));
    assert_eq!(declare(&Named::Node(node)), Err(Error::UnexpectedType));
    let root = acpi::machine::namespace::Node::ROOT;
    assert_eq!(Named::Node(node).locate(&machine, root), Ok(node));
    assert_eq!(target.locate(&machine, root), Ok(node));
    let text = Object::from("DEV0").read::<Named<'_>>().unwrap();
    assert_eq!(text.locate(&machine, root), Ok(node));
    let stranger = Object::from("DEV9").read::<Named<'_>>().unwrap();
    assert_eq!(stranger.locate(&machine, root), Err(Error::UndefinedName));
    assert_eq!(
        Object::from("9DEV").read::<Named<'_>>(),
        Err(Error::InvalidText)
    );
    assert_eq!(
        Object::Integer(0).read::<Named<'_>>(),
        Err(Error::UnexpectedType)
    );
}

#[test]
fn packages_accept_missing_tails_and_surplus_elements() {
    let numbers = |count: usize| {
        let mut objects = vec![Object::Integer(1); 16];
        objects.extend(["model", "serial", "chemistry", "maker"].map(Object::from));
        objects.extend([Object::Integer(0x10), Object::Integer(99)]);
        objects.truncate(count);
        objects
    };
    let swapping = |count| {
        let objects = numbers(count);
        let information = Object::from(objects.as_slice()).read::<BatteryInformation<'_>>();
        information.map(|information| information.swapping)
    };
    assert_eq!(swapping(22), Ok(Swapping::Hot));
    assert_eq!(swapping(21), Ok(Swapping::Hot));
    assert_eq!(swapping(20), Ok(Swapping::Never));
    assert_eq!(swapping(19), Err(Error::IndexOutOfBounds));
    let mut vacant = numbers(21);
    vacant[20] = Object::Uninitialized;
    let information = Object::from(vacant.as_slice()).read::<BatteryInformation<'_>>();
    assert_eq!(
        information.map(|information| information.swapping),
        Ok(Swapping::Never)
    );
}

#[test]
fn counts_limit_what_is_read_and_follow_what_is_written() {
    let state = |kind| IdleState {
        register: REGISTER,
        kind,
        latency_microseconds: 1,
        milliwatts: None,
    };
    let states = [state(1), state(2)];
    let idle = IdleStates {
        states: Sequence::new(&states),
    };
    declares! {
        IdleStates<'_>: idle,
    }
    let mut buffer = [0; 32];
    let mut writer = Writer::new(&mut buffer);
    writer
        .write(&Template::new(&[Descriptor::Register(REGISTER)]))
        .unwrap();
    let register = Object::Buffer(writer.finish());
    let row = [register, 1.into(), 1.into(), u64::MAX.into()];
    let element = Object::from(row.as_slice());
    let count = |count: u64| {
        let objects = [count.into(), element, element, Object::Uninitialized];
        let idle = Object::from(objects.as_slice()).read::<IdleStates<'_>>();
        idle.map(|idle| idle.states.length())
    };
    assert_eq!(count(0), Ok(0));
    assert_eq!(count(1), Ok(1));
    assert_eq!(count(2), Ok(2));
    assert_eq!(count(3), Ok(2));
    assert_eq!(count(u64::MAX), Ok(2));
}

#[test]
fn rows_lie_flat_inside_their_package() {
    let update = |value| RegisterUpdate { mask: 1, value };
    let record = ExpressRecord {
        uncorrectable_error_mask: update(1),
        uncorrectable_error_severity: update(2),
        correctable_error_mask: update(3),
        error_capabilities: update(4),
        device_control: update(5),
        link_control: update(6),
        secondary_error_severity: update(7),
        secondary_error_mask: update(8),
    };
    let code = declare(&record).unwrap();
    assert_eq!(code[..5], [0x12, 0x1C, 18, 0x0A, 2]);
    assert_eq!(code.len(), 29);
    declares! {
        ExpressRecord: record,
    }
    let path = Named::Path(path("\\DEV0"));
    let relation = ActiveRelation {
        source: path,
        target: path,
        weight_percent: 50,
        level_percents: [
            Some(9),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ],
    };
    assert_eq!(declare(&relation).unwrap()[2], 13);
    let short = [Object::Integer(2); 17];
    let short = Object::from(short.as_slice()).read::<ExpressRecord>();
    assert_eq!(short, Err(Error::IndexOutOfBounds));
}

#[test]
fn objects_become_terms_again() {
    let inner = [
        Object::from("text"),
        Object::Buffer(&[1, 2]),
        Object::Integer(3),
    ];
    let outer = [Object::from(inner.as_slice()), Object::Integer(4)];
    let object = Object::from(outer.as_slice());
    declares! {
        Object<'_>: object,
    }
    let assemble = |object: Object<'_>, place| {
        let mut memory = [0; 64];
        object.assemble(place, &mut Writer::new(&mut memory))
    };
    assert_eq!(
        assemble(object, Argument::Byte),
        Err(Error::InvalidInstruction)
    );
    assert_eq!(assemble(Object::Integer(1), Argument::Byte), Ok(()));
    assert_eq!(
        assemble(Object::Uninitialized, Argument::Term),
        Err(Error::UninitializedValue)
    );
    let mut nested = vec![Object::Integer(0)];
    let mut levels = Vec::new();
    for _ in 0..17 {
        let level: &'static [Object<'static>] = Vec::leak(nested);
        nested = vec![Object::from(level)];
        levels.push(nested[0]);
    }
    assert_eq!(assemble(levels[15], Argument::Term), Ok(()));
    assert_eq!(
        assemble(levels[16], Argument::Term),
        Err(Error::ValueOutOfRange)
    );
}

#[test]
fn typed_terms_only_fit_where_values_belong() {
    let mut memory = [0; 64];
    let mut place = |place| REGISTER.assemble(place, &mut Writer::new(&mut memory));
    assert_eq!(place(Argument::Term), Ok(()));
    assert_eq!(place(Argument::Elements), Ok(()));
    assert_eq!(place(Argument::Name), Err(Error::InvalidInstruction));
    assert_eq!(place(Argument::Target), Err(Error::InvalidInstruction));
    let long = [Object::Integer(0); 300];
    let code = declare(&Object::from(long.as_slice())).unwrap();
    assert_eq!(code[..6], [0x13, 0x41, 0x13, 0x0B, 0x2C, 0x01]);
    let mut laboratory = Laboratory::new(name("LONG", Object::from(long.as_slice())));
    let (machine, _) = laboratory.boot();
    let object = machine.object(locate(&machine, "LONG")).unwrap();
    assert_eq!(object.package().unwrap().length(), 300);
    assert_eq!(object, Object::from(long.as_slice()));
    let mut laboratory = Laboratory::new(name("DATA", Buffer(&[1])));
    let (machine, _) = laboratory.boot();
    assert_eq!(
        machine.object(locate(&machine, "DATA")),
        Ok(Object::Buffer(&[1]))
    );
}
