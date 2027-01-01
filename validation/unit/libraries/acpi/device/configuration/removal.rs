// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of removal: locks, dependencies, docks and ejection in every sleeping state.

use acpi::Error;
use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::machine::sequence::Sequence;
use acpi::machine::shape::Named;

use crate::{Laboratory, answers, locate, name, path, recorded, recording};

#[test]
fn devices_can_be_locked_and_docked() {
    let path = path("\\DEV1");
    answers! {
        Device,
        (
            name("_RMV", 1_u8),
            recording("_LCK", 1, 0_u8),
            name("_EJD", "\\DEV1"),
            name("_EDL", Package((path,))),
            recording("_DCK", 1, 1_u8),
            name("_BDN", 0x1234_u16),
        ),
        |other|
        is_removable() => true,
        set_lock(true) => (); "0x1",
        ejection_dependency() => Named::Path(path),
        ejection_dependents() => Sequence::new(&[other]),
        dock(false) => true; "0x0",
        dock_identifier() => 0x1234,
    }
}

#[test]
fn ejection_depends_on_the_sleeping_state() {
    let mut laboratory = Laboratory::with_device(&recording("_EJ4", 1, 0_u8));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    assert_eq!(device.eject(&mut machine, host, 0), Ok(None));
    assert_eq!(recorded(&machine), "");
    assert_eq!(device.eject(&mut machine, host, 4), Ok(Some(())));
    assert_eq!(recorded(&machine), "0x1");
    let refused = device.eject(&mut machine, host, 5);
    assert_eq!(refused, Err(Error::ValueOutOfRange));
}
