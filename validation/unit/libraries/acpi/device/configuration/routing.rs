// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of interrupt routes: global numbers, links, swapped fields and both directions.

use acpi::Error;
use acpi::bytecode::assembly::Package;
use acpi::device::configuration::routing::{
    InterruptPin, InterruptRoute, InterruptSource, PeripheralBus,
};
use acpi::device::identity::address::SlotAddress;
use acpi::machine::object::Object;
use acpi::machine::sequence::Sequence;
use acpi::machine::shape::Named;

use crate::{answers, assemble, declares, name, path};

const SLOT: SlotAddress = SlotAddress {
    slot: 1,
    function: SlotAddress::EVERY_FUNCTION,
};

fn global(pin: InterruptPin, index: u32) -> InterruptRoute<'static> {
    InterruptRoute {
        address: SLOT,
        pin,
        source: InterruptSource::Global(index),
    }
}

#[test]
fn routes_lead_to_numbers_or_links() {
    let link = path("\\DEV1");
    answers! {
        PeripheralBus,
        name(
            "_PRT",
            Package((
                Package((0x0001_FFFF_u32, 0_u8, 0_u8, 16_u8)),
                Package((0x0001_FFFF_u32, 1_u8, link, 2_u8)),
                Package((0x0001_FFFF_u32, 2_u8, 3_u8, link)),
            )),
        ),
        |link|
        interrupt_routes() => Sequence::new(&[
            global(InterruptPin::A, 16),
            InterruptRoute {
                address: SLOT,
                pin: InterruptPin::B,
                source: InterruptSource::Link {
                    device: link,
                    index: 2,
                },
            },
            InterruptRoute {
                address: SLOT,
                pin: InterruptPin::C,
                source: InterruptSource::Link {
                    device: link,
                    index: 3,
                },
            },
        ]),
    }
}

#[test]
fn routes_can_be_declared() {
    declares! {
        InterruptRoute<'_>: global(InterruptPin::D, 19),
    }
    let elements = Package((0x0001_FFFF_u32, 3_u8, 0_u8, 19_u8));
    assert_eq!(
        assemble(name("DATA", global(InterruptPin::D, 19))),
        assemble(name("DATA", elements))
    );
    let mut memory = [0; 32];
    let mut writer = acpi::foundation::writer::Writer::new(&mut memory);
    let route = InterruptRoute {
        address: SLOT,
        pin: InterruptPin::A,
        source: InterruptSource::Link {
            device: Named::Path(path("LNKA")),
            index: 0,
        },
    };
    acpi::machine::shape::Shape::declare(&route, &mut writer).unwrap();
    assert_eq!(
        writer.finish(),
        b"\x12\x0D\x04\x0C\xFF\xFF\x01\x00\x00LNKA\x00"
    );
}

#[test]
fn incomplete_routes_are_refused() {
    let elements = [Object::Integer(0); 3];
    let route = Object::from(elements.as_slice()).read::<InterruptRoute<'_>>();
    assert_eq!(route, Err(Error::IndexOutOfBounds));
    let elements = [0, 0].map(Object::from);
    let elements = [elements[0], elements[1], "9".into(), "9".into()];
    let route = Object::from(elements.as_slice()).read::<InterruptRoute<'_>>();
    assert_eq!(route, Err(Error::InvalidText));
}
