// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of device properties: sections, keys, subordinate packages and malformed neighbors.

use acpi::Error;
use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::configuration::property::{Property, PropertySection, Subordinate};
use acpi::foundation::identifier::UniversallyUniqueIdentifier;
use acpi::machine::object::Object;
use acpi::machine::sequence::{Rows, Sequence};
use acpi::machine::shape::Named;

use crate::{Laboratory, answers, locate, name, path};

#[test]
fn sections_hold_properties_and_subordinates() {
    let pair = [Object::from("speed"), Object::Integer(9600)];
    let content = [Object::from(pair.as_slice())];
    let pair = [Object::from("port"), Object::from("PRT0")];
    let children = [Object::from(pair.as_slice())];
    let sections = [
        PropertySection {
            identifier: PropertySection::PROPERTIES,
            content: Object::from(content.as_slice()),
        },
        PropertySection {
            identifier: PropertySection::SUBORDINATES,
            content: Object::from(children.as_slice()),
        },
    ];
    answers! {
        Device, name("_DSD", Rows::new(&sections)),
        properties() => Rows::new(&sections),
    }
    let property = Property {
        key: "speed".into(),
        value: Object::Integer(9600),
    };
    assert_eq!(sections[0].properties(), Ok(Sequence::new(&[property])));
    let subordinate = Subordinate {
        key: "port".into(),
        target: Named::Path(path("PRT0")),
    };
    assert_eq!(
        sections[1].subordinates(),
        Ok(Sequence::new(&[subordinate]))
    );
}

#[test]
fn sections_have_fixed_identifiers() {
    let known = [
        PropertySection::PROPERTIES,
        PropertySection::SUBORDINATES,
        PropertySection::BUFFERS,
    ];
    assert_eq!(
        known.map(|identifier| identifier.to_string()),
        [
            "daffd814-6eba-4d8c-8a91-bc9bbf4aa301",
            "dbb8e3e6-5886-4ba6-8795-1319f52a966b",
            "edb12dd0-363d-4085-a3d2-49522ca160c4",
        ]
    );
}

#[test]
fn properties_are_found_by_key() {
    let foreign = UniversallyUniqueIdentifier::new(7);
    let mut laboratory = Laboratory::with_device(&name(
        "_DSD",
        Package((
            foreign,
            Package((Package(("speed", 1_u8)),)),
            PropertySection::PROPERTIES,
            Package((Package(("mode",)), 5_u8, Package(("speed", 2_u8)))),
            PropertySection::PROPERTIES,
            Package((
                Package(("speed", 3_u8)),
                Package(("lanes", Package((0_u8, 1_u8)))),
            )),
        )),
    ));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let sections = device.properties(&mut machine, host).unwrap().unwrap();
    assert_eq!(sections.length(), 3);
    assert_eq!(sections.property("speed"), Some(Object::Integer(2)));
    let lanes = [0, 1].map(Object::from);
    assert_eq!(
        sections.property("lanes"),
        Some(Object::from(lanes.as_slice()))
    );
    assert_eq!(sections.property("mode"), None);
    let broken = sections.get(1).unwrap().unwrap().properties().unwrap();
    assert_eq!(broken.get(0), Some(Err(Error::IndexOutOfBounds)));
    assert_eq!(broken.get(1), Some(Err(Error::UnexpectedType)));
}
