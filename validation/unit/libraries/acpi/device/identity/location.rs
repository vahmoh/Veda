// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of physical locations: the exact bit positions, the older short form and the round trip.

use acpi::Error;
use acpi::bytecode::assembly::{Buffer, Package};
use acpi::device::Device;
use acpi::device::identity::location::{
    Appearance, ConnectorShape, HorizontalPosition, Offset, Panel, PhysicalLocation, Placement,
    VerticalPosition,
};
use acpi::machine::sequence::Sequence;

use crate::{answers, assert_encoding, codes, declares, name, positions, refuse};

const BYTES: [u8; 20] = [
    0x82, 0x11, 0x22, 0x33, 0x34, 0x12, 0x78, 0x56, 0xA1, 0x1C, 0x81, 0x01, 0x07, 0x02, 0x91, 0x02,
    0x01, 0x00, 0x02, 0x00,
];

const LOCATION: PhysicalLocation = PhysicalLocation {
    appearance: Appearance {
        revision: 2,
        ignores_color: true,
        red: 0x11,
        green: 0x22,
        blue: 0x33,
        width_millimeters: 0x1234,
        height_millimeters: 0x5678,
    },
    placement: Placement {
        is_visible: true,
        is_on_dock: false,
        is_on_lid: false,
        panel: Panel::Front,
        vertical_position: VerticalPosition::Lower,
        horizontal_position: HorizontalPosition::Left,
        shape: ConnectorShape::Unknown(7),
        is_grouped_vertically: false,
        group_token: 2,
        group_position: 3,
        is_bay: false,
        is_ejectable: true,
        needs_system_to_eject: true,
        cabinet: 0x81,
        card_cage: 0x40,
        is_reference: false,
        rotation: 2,
        order: 5,
    },
    offset: Some(Offset {
        vertical_millimeters: 1,
        horizontal_millimeters: 2,
    }),
};

#[test]
fn every_bit_is_where_it_belongs() {
    assert_encoding(&LOCATION, &BYTES);
    let short = PhysicalLocation {
        offset: None,
        ..LOCATION
    };
    assert_encoding(&short, &BYTES[..16]);
    declares! {
        PhysicalLocation: LOCATION,
        PhysicalLocation: short,
    }
}

#[test]
fn devices_have_one_or_several_locations() {
    answers! {
        Device, name("_PLD", Package((Buffer(&BYTES), Buffer(&BYTES)))),
        physical_locations() => Sequence::new(&[LOCATION, LOCATION]),
    }
    answers! {
        Device, name("_PLD", Buffer(&BYTES)),
        physical_locations() => Sequence::new(&[LOCATION]),
    }
}

#[test]
fn values_beyond_their_bits_are_refused() {
    let mut location = LOCATION;
    location.placement.rotation = 16;
    assert_eq!(refuse(&location), Error::ValueOutOfRange);
    assert_eq!(7 * Placement::DEGREES_PER_ROTATION, 315);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        Panel: u8 {
            Top = 0,
            Bottom = 1,
            Left = 2,
            Right = 3,
            Front = 4,
            Back = 5,
        }
        VerticalPosition: u8 {
            Upper = 0,
            Center = 1,
            Lower = 2,
        }
        HorizontalPosition: u8 {
            Left = 0,
            Center = 1,
            Right = 2,
        }
        ConnectorShape: u8 {
            Round = 0,
            Oval = 1,
            Square = 2,
            VerticalRectangle = 3,
            HorizontalRectangle = 4,
            VerticalTrapezoid = 5,
            HorizontalTrapezoid = 6,
            Chamfered = 8,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        Appearance {
            revision = 0..=6,
            ignores_color = 7,
            red = 8..=15,
            green = 16..=23,
            blue = 24..=31,
            width_millimeters = 32..=47,
            height_millimeters = 48..=63,
        }
        Placement {
            is_visible = 0,
            is_on_dock = 1,
            is_on_lid = 2,
            panel = 3..=5,
            vertical_position = 6..=7,
            horizontal_position = 8..=9,
            shape = 10..=13,
            is_grouped_vertically = 14,
            group_token = 15..=22,
            group_position = 23..=30,
            is_bay = 31,
            is_ejectable = 32,
            needs_system_to_eject = 33,
            cabinet = 34..=41,
            card_cage = 42..=49,
            is_reference = 50,
            rotation = 51..=54,
            order = 55..=59,
        }
        Offset {
            vertical_millimeters = 0..=15,
            horizontal_millimeters = 16..=31,
        }
    }
}
