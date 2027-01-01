// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of device resources: current, possible and chosen templates, and fixed register providers.

use acpi::Error;
use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::foundation::identifier::CompressedIdentifier;
use acpi::machine::object::Object;
use acpi::machine::sequence::Sequence;
use acpi::resource::descriptor::Descriptor;
use acpi::resource::range::{PortDecoding, PortForm, PortRange};
use acpi::resource::template::Template;

use crate::{Laboratory, answers, locate, name, recorded, recording};

const PORTS: PortRange = PortRange {
    form: PortForm::Fixed,
    decoding: PortDecoding::Bits10,
    minimum: 0x70,
    maximum: 0x70,
    alignment: 1,
    length: 2,
};

#[test]
fn resources_are_templates() {
    let ports = [Descriptor::Ports(PORTS)];
    let identifier = CompressedIdentifier::parse("PNP0C02").unwrap();
    answers! {
        Device,
        (
            name("_CRS", Template::new(&ports)),
            name("_PRS", Template::new(&[Descriptor::EndDependent])),
            name("_DMA", Template::new(&[])),
            recording("_SRS", 1, 0_u8),
            recording("_DIS", 0, 0_u8),
            name("_FIX", Package((identifier,))),
        ),
        resources() => Template::new(&ports),
        possible_resources() => Template::new(&[Descriptor::EndDependent]),
        direct_memory_access() => Template::new(&[]),
        set_encoded_resources(&[0x79, 0x00]) => (); "Buffer([79, 00])",
        disable() => (); "",
        fixed_registers() => Sequence::new(&[identifier]),
    }
}

#[test]
fn chosen_resources_are_encoded_in_borrowed_memory() {
    let ports = [Descriptor::Ports(PORTS)];
    let mut laboratory = Laboratory::with_device(&recording("_SRS", 1, 0_u8));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let mut memory = [0; 16];
    let template = Template::new(&ports);
    let outcome = device.set_resources(&mut machine, host, &template, &mut memory);
    assert_eq!(outcome, Ok(Some(())));
    assert_eq!(recorded(&machine), "Buffer([4B, 70, 00, 02, 79, 00])");
    let outcome = device.set_resources(&mut machine, host, &template, &mut [0; 4]);
    assert_eq!(outcome, Err(Error::InsufficientSpace));
    let other = Device::new(locate(&machine, "DEV1"));
    let outcome = other.set_resources(&mut machine, host, &template, &mut memory);
    assert_eq!(outcome, Ok(None));
    assert_ne!(machine.object(device.node()), Ok(Object::Integer(0)));
}
