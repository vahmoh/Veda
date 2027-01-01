// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of power resources: switching them and finding out which ones a device needs.

use acpi::Error;
use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::power::resource::PowerResource;
use acpi::device::power::state::PowerState;
use acpi::machine::object::Object;
use acpi::machine::sequence::Sequence;
use acpi::machine::shape::Named;

use crate::{Laboratory, answers, locate, name, path, recording};

#[test]
fn resources_are_switched() {
    answers! {
        PowerResource,
        (
            name("_STA", 1_u8),
            recording("_ON_", 0, 0_u8),
            recording("_OFF", 0, 0_u8),
            recording("_RST", 0, 0_u8),
        ),
        is_on() => true,
        turn_on() => (); "",
        turn_off() => (); "",
        reset() => (); "",
    }
}

#[test]
fn devices_list_their_resources() {
    let resource = path("\\DEV1");
    answers! {
        Device,
        (
            name("_PR0", Package((resource,))),
            name("_PR3", Package((resource, resource))),
            name("_PRE", Package((resource,))),
            name("_PRR", Package((resource,))),
            recording("_RST", 0, 0_u8),
        ),
        |resource|
        power_resources(PowerState::FullyOn) => Sequence::new(&[resource]),
        power_resources(PowerState::HotOff) => Sequence::new(&[resource, resource]),
        enumeration_resources() => Sequence::new(&[resource]),
        reset_resource() => Sequence::new(&[resource]),
        reset() => (); "",
    }
    let mut laboratory = Laboratory::with_device(&name("_PR0", Package((resource,))));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let unknown = device.power_resources(&mut machine, host, PowerState::Unknown(9));
    assert_eq!(unknown, Err(Error::ValueOutOfRange));
    let cold = device.power_resources(&mut machine, host, PowerState::ColdOff);
    assert_eq!(cold, Ok(None));
    let text = Object::from("PWRA").read::<Named<'_>>();
    assert_eq!(text, Ok(Named::Path(path("PWRA"))));
}

#[test]
fn switches_are_only_used_when_needed() {
    let mut laboratory = Laboratory::from_source(
        "Name (LOG, 0) PowerResource (MAIN, 0, 0) {
            Method (_STA) { Return (LOG & 1) }
            Method (_ON) { LOG++ }
            Method (_OFF) { LOG++ }
        }",
    );
    let (mut machine, host) = laboratory.boot();
    let resource = PowerResource::new(locate(&machine, "MAIN"));
    let switches = [(false, 0), (true, 1), (true, 1), (false, 2), (false, 2)];
    for (is_on, expected) in switches {
        assert_eq!(resource.ensure(&mut machine, host, is_on), Ok(()));
        let log = locate(&machine, "LOG");
        assert_eq!(machine.object(log), Ok(Object::Integer(expected)));
    }
}
