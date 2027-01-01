// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Physical locations: where on the machine a connector sits and what it looks like from outside.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::record::record;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::buffers;

record! {
    pub struct PhysicalLocation {
        appearance: Appearance,
        placement: Placement,
        offset: Option<Offset>,
    }
}

buffers!(PhysicalLocation,);

bits! {
    pub struct Appearance: u64 {
        revision: u8 = 0..=6,
        ignores_color: bool = 7,
        red: u8 = 8..=15,
        green: u8 = 16..=23,
        blue: u8 = 24..=31,
        width_millimeters: u16 = 32..=47,
        height_millimeters: u16 = 48..=63,
    }
}

bits! {
    pub struct Placement: u64 {
        is_visible: bool = 0,
        is_on_dock: bool = 1,
        is_on_lid: bool = 2,
        panel: Panel = 3..=5,
        vertical_position: VerticalPosition = 6..=7,
        horizontal_position: HorizontalPosition = 8..=9,
        shape: ConnectorShape = 10..=13,
        is_grouped_vertically: bool = 14,
        group_token: u8 = 15..=22,
        group_position: u8 = 23..=30,
        is_bay: bool = 31,
        is_ejectable: bool = 32,
        needs_system_to_eject: bool = 33,
        cabinet: u8 = 34..=41,
        card_cage: u8 = 42..=49,
        is_reference: bool = 50,
        rotation: u8 = 51..=54,
        order: u8 = 55..=59,
    }
}

impl Placement {
    pub const DEGREES_PER_ROTATION: u16 = 45;
}

bits! {
    pub struct Offset: u32 {
        vertical_millimeters: u16 = 0..=15,
        horizontal_millimeters: u16 = 16..=31,
    }
}

enumeration! {
    pub enum Panel: u8 {
        Top = 0,
        Bottom = 1,
        Left = 2,
        Right = 3,
        Front = 4,
        Back = 5,
    }
}

enumeration! {
    pub enum VerticalPosition: u8 {
        Upper = 0,
        Center = 1,
        Lower = 2,
    }
}

enumeration! {
    pub enum HorizontalPosition: u8 {
        Left = 0,
        Center = 1,
        Right = 2,
    }
}

enumeration! {
    pub enum ConnectorShape: u8 {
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

interface! {
    Device {
        physical_locations<'machine>() -> Sequence<'machine, PhysicalLocation> = b"_PLD",
    }
}
