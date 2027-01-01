// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of identifiers: numbers and text that mean the same, and the search for devices.

use acpi::Error;
use acpi::bytecode::assembly::{Package, Term};
use acpi::bytecode::operation::Operation;
use acpi::device::Device;
use acpi::device::identity::identifier::{Class, Identifier, Search, UniqueIdentifier};
use acpi::foundation::identifier::CompressedIdentifier;
use acpi::foundation::writer::Writer;
use acpi::machine::object::Object;
use acpi::machine::sequence::Sequence;
use acpi::machine::shape::Shape;

use crate::{Laboratory, answers, declares, device, locate, name};

fn number(text: &str) -> CompressedIdentifier {
    CompressedIdentifier::parse(text).unwrap()
}

#[test]
fn devices_say_what_they_are() {
    let class = Class {
        category: 1,
        subcategory: 6,
        interface: 1,
    };
    let compatible = [
        Identifier::Text("ACPI0001".into()),
        Identifier::Number(number("PNP0C09")),
    ];
    answers! {
        Device,
        (
            name("_HID", number("PNP0C0A")),
            name("_CID", Package(("ACPI0001", number("PNP0C09")))),
            name("_UID", "first"),
            name("_SUB", "MSFT0001"),
            name("_HRV", 2_u8),
            name("_CLS", class),
        ),
        hardware_identifier() => Identifier::Text("PNP0C0A".into()),
        compatible_identifiers() => Sequence::new(&compatible),
        unique_identifier() => UniqueIdentifier::Text("first".into()),
        subsystem_identifier() => "MSFT0001".into(),
        hardware_revision() => 2,
        class() => class,
    }
    answers! {
        Device, (name("_CID", "PNP0A03"), name("_UID", 4_u8)),
        compatible_identifiers() => Sequence::new(&[Identifier::Text("PNP0A03".into())]),
        unique_identifier() => UniqueIdentifier::Number(4),
    }
}

#[test]
fn spelling_does_not_matter() {
    let (spelled, numbered) = (
        Identifier::Text("PNP0C0A".into()),
        Identifier::Number(number("PNP0C0A")),
    );
    assert_eq!(spelled, numbered);
    assert_eq!(numbered, spelled);
    assert_eq!(spelled, spelled);
    assert_eq!(numbered, numbered);
    assert_ne!(numbered, Identifier::Text("PNP0C0B".into()));
    assert_ne!(numbered, Identifier::Number(number("PNP0C0B")));
    assert!(numbered.is("PNP0C0A") && numbered.is("pnp0c0a"));
    assert!(spelled.is("PNP0C0A") && spelled.is("pnp0c0a"));
    assert!(!spelled.is("PNP0C0") && !numbered.is("PNP0C0"));
    assert_eq!(format!("{spelled} {numbered}"), "PNP0C0A PNP0C0A");
    declares! {
        Identifier<'_>: numbered,
        Identifier<'_>: spelled,
        UniqueIdentifier<'_>: UniqueIdentifier::Number(u64::MAX),
        UniqueIdentifier<'_>: UniqueIdentifier::Text("text".into()),
    }
}

#[test]
fn marks_and_case_do_not_matter() {
    let read = |text: &'static str| Object::from(text).read::<Identifier<'_>>().unwrap();
    for text in ["PNP0C0A", "*PNP0C0A", "pnp0c0a", "*Pnp0c0A", "***PNP0C0A"] {
        let identifier = read(text);
        assert!(identifier.is("PNP0C0A"), "{text}");
        assert_eq!(identifier, Identifier::Number(number("PNP0C0A")));
        assert_eq!(Identifier::Number(number("PNP0C0A")), identifier);
        assert_eq!(identifier, read("PNP0C0A"));
    }
    assert_eq!(read("*PNP0C0A").to_string(), "PNP0C0A");
    assert_eq!(read("**PNP0C0A").to_string(), "PNP0C0A");
    assert_eq!(read("**"), Identifier::Text("".into()));
    assert_ne!(read("PNP0C0A*"), read("PNP0C0A"));
    let marked = Identifier::Text("*PNP0C0A".into());
    let mut writer = Writer::measuring();
    assert_eq!(marked.declare(&mut writer), Err(Error::InvalidText));
    let unique = Object::from("*1").read::<UniqueIdentifier<'_>>();
    assert_eq!(unique, Ok(UniqueIdentifier::Text("*1".into())));
}

fn battery(path: &str, status: Option<u8>) -> impl Term {
    let status = status.map(|status| name("_STA", status));
    device(path, (name("_HID", number("PNP0C0A")), status))
}

fn search(terms: impl Term) -> Vec<Result<String, Error>> {
    let mut laboratory = Laboratory::new(terms);
    let (mut machine, host) = laboratory.boot();
    let mut search = Search::new(&["PNP0C0A", "ACPI0003"]);
    let mut found = Vec::new();
    loop {
        match search.next(&mut machine, host) {
            Ok(None) => return found,
            Ok(Some(device)) => found.push(Ok(machine.path(device.node()).to_string())),
            Err(error) => found.push(Err(error)),
        }
    }
}

#[test]
fn searches_visit_every_present_device() {
    let compatible = name("_CID", Package(("PNP0000", "ACPI0003")));
    let foreign = name("_CID", "PNP0000");
    let found = search((
        battery("BAT0", None),
        battery("BAT1", Some(0x1F)),
        battery("BAT2", Some(0x00)),
        device("ADP0", (compatible, battery("BAT3", Some(0x0B)))),
        device("NONE", (foreign, battery("BAT4", None))),
        battery("BAT5", Some(0x07)),
        Operation::ThermalZone.of(("ZONE", name("_HID", number("PNP0C0A")))),
    ));
    let expected = [
        "\\BAT0",
        "\\BAT1",
        "\\ADP0",
        "\\ADP0.BAT3",
        "\\NONE.BAT4",
        "\\BAT5",
    ];
    assert_eq!(found, expected.map(|path| Ok(path.to_string())));
}

#[test]
fn searches_enter_absent_parents_only_if_they_function() {
    let identifier = name("_HID", number("PNP0C0A"));
    let child = battery("BAT1", None);
    let found = search((
        device("GONE", (name("_STA", 0x00_u8), battery("BAT0", None))),
        device("WORK", (name("_STA", 0x08_u8), identifier, child)),
    ));
    assert_eq!(found, [Ok("\\WORK.BAT1".to_string())]);
}

#[test]
fn searches_survive_broken_devices() {
    let found = search((
        device("BAD0", name("_STA", "text")),
        device("BAD1", name("_HID", Package(()))),
        battery("BAT0", None),
    ));
    let error = || Err(Error::UnexpectedType);
    assert_eq!(found, [error(), error(), Ok("\\BAT0".to_string())]);
}

#[test]
fn devices_can_be_asked_directly() {
    let mut laboratory = Laboratory::new((battery("BAT0", None), device("NONE", ())));
    let (mut machine, host) = laboratory.boot();
    let mut ask = |path: &str, names: &[&str]| {
        let device = Device::new(locate(&machine, path));
        device.is_any_of(&mut machine, host, names)
    };
    assert_eq!(ask("BAT0", &["PNP0C09", "PNP0C0A"]), Ok(true));
    assert_eq!(ask("BAT0", &["PNP0C09"]), Ok(false));
    assert_eq!(ask("BAT0", &[]), Ok(false));
    assert_eq!(ask("NONE", &["PNP0C0A"]), Ok(false));
}
