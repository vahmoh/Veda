// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of system management buses: placement behind a controller and transfers through methods.

use acpi::Error;
use acpi::bytecode::assembly::{Buffer, Package};
use acpi::device::platform::bus::{
    BusAnswer, BusInformation, BusRequest, ControllerBus, ControllerPlacement, MethodBus,
};
use acpi::machine::object::Object;
use acpi::machine::sequence::Sequence;

use crate::{answers, declares, name, positions, recording};

const REQUEST: BusRequest = BusRequest {
    protocol: 9,
    target: 0x16,
    command: 0x0A,
};

#[test]
fn controllers_place_their_buses() {
    answers! {
        ControllerBus, name("_EC_", 0x2110_u16),
        placement() => ControllerPlacement {
            query: 0x10,
            offset: 0x21,
        },
    }
}

#[test]
fn methods_transfer_whole_messages() {
    answers! {
        MethodBus,
        (
            name("_SBI", Package((0x10_u8, Buffer(&[1, 2])))),
            name("_SBA", Package((0x10_u8, 0x0C_u8))),
            recording("_SBR", 3, Package((0_u8, 2_u8, 0x1234_u16))),
            recording("_SBW", 5, 0x07_u8),
            recording("_SBT", 4, Package((0_u8,))),
        ),
        information() => BusInformation {
            version: 0x10,
            description: &[1, 2],
        },
        alert() => Sequence::new(&[0x10, 0x0C]),
        read(REQUEST) => BusAnswer {
            status: 0,
            length: 2,
            data: Object::Integer(0x1234),
        }; "0x9, 0x16, 0xA",
        transfer(REQUEST, Object::Integer(5)) => BusAnswer {
            status: 0,
            length: 0,
            data: Object::Uninitialized,
        }; "0x9, 0x16, 0xA, 0x5",
    }
    answers! {
        MethodBus, recording("_SBW", 5, Package((0x07_u8,))),
        write(REQUEST, 3, Object::Buffer(&[1, 2, 3])) => BusAnswer {
            status: 7,
            length: 0,
            data: Object::Uninitialized,
        }; "0x9, 0x16, 0xA, 0x3, Buffer([01, 02, 03])",
    }
    declares! {
        BusAnswer<'_>: BusAnswer {
            status: 1,
            length: 2,
            data: Object::Integer(3),
        },
    }
    let number = Object::Integer(7).read::<BusAnswer<'_>>();
    assert_eq!(number, Err(Error::UnexpectedType));
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ControllerPlacement {
            query = 0..=7,
            offset = 8..=15,
        }
    }
}
