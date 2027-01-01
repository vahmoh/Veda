// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of interrupt controllers as devices: model, base numbers and late structures.

use acpi::bytecode::assembly::Buffer;
use acpi::device::Device;
use acpi::device::configuration::interrupt::InterruptModel;
use acpi::foundation::list::List;
use acpi::resource::descriptor::Descriptor;
use acpi::resource::template::Template;
use acpi::table::processor::interrupt::{
    InputOutputController, InterruptController, LocalController, ProcessorAvailability,
};

use crate::{Laboratory, answers, codes, locate, name, recorded, recording};

#[test]
fn controllers_describe_themselves() {
    let controller = InputOutputController {
        identifier: 2,
        address: 0xFEC0_0000,
        first_interrupt: 24,
    };
    let bytes = [1, 12, 2, 0, 0, 0, 0xC0, 0xFE, 24, 0, 0, 0];
    answers! {
        Device,
        (
            recording("_PIC", 1, 0_u8),
            name("_GSB", 24_u8),
            name("_MAT", Buffer(&bytes)),
            name("_AEI", Template::new(&[Descriptor::EndDependent])),
        ),
        set_interrupt_model(InterruptModel::Advanced) => (); "0x1",
        interrupt_base() => 24,
        interrupt_controllers() => List::new(&[InterruptController::InputOutput(controller)]),
        event_interrupts() => Template::new(&[Descriptor::EndDependent]),
    }
}

#[test]
fn a_controller_fits_into_a_number() {
    let mut laboratory = Laboratory::from_source(
        "OperationRegion (REGI, SystemMemory, 0x100, 8)
        Field (REGI, DWordAcc, NoLock, Preserve) {FLD0, 64}
        Device (DEV0) {Name (_ADR, 0) Method (_MAT) {Return (FLD0)}}",
    );
    laboratory.host.store(0x100, &[0, 8, 3, 5, 1, 0, 0, 0]);
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let controllers = device.interrupt_controllers(&mut machine, host);
    let controller = LocalController {
        processor: 3,
        identifier: 5,
        availability: ProcessorAvailability {
            is_enabled: true,
            ..ProcessorAvailability::default()
        },
    };
    let expected = [InterruptController::Local(controller)];
    assert_eq!(controllers, Ok(Some(List::new(&expected))));
}

#[test]
fn the_model_is_announced_at_the_root() {
    let mut laboratory = Laboratory::new((name("SEEN", 0_u8), recording("_PIC", 1, 0_u8)));
    let (mut machine, host) = laboratory.boot();
    let outcome = InterruptModel::Generic.announce(&mut machine, host);
    assert!(outcome.is_err());
    let mut laboratory = Laboratory::new((
        name("SEEN", acpi::bytecode::assembly::Package(())),
        recording("_PIC", 1, 0_u8),
    ));
    let (mut machine, host) = laboratory.boot();
    let outcome = InterruptModel::Generic.announce(&mut machine, host);
    assert_eq!(outcome, Ok(Some(())));
    assert_eq!(recorded(&machine), "0x4");
    let mut laboratory = Laboratory::new(());
    let (mut machine, host) = laboratory.boot();
    assert_eq!(
        InterruptModel::Legacy.announce(&mut machine, host),
        Ok(None)
    );
}

#[test]
fn every_name_has_its_code() {
    codes! {
        InterruptModel: u32 {
            Legacy = 0,
            Advanced = 1,
            Streamlined = 2,
            Generic = 4,
            Core = 5,
            Hart = 6,
        }
    }
}
