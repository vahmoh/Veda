// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Addresses on parent buses, in the encoding each kind of bus defines for them.

use crate::foundation::bits::bits;
use crate::machine::query::{Device, interface};

bits! {
    pub struct SlotAddress: u32 {
        function: u16 = 0..=15,
        slot: u16 = 16..=31,
    }
}

impl SlotAddress {
    pub const EVERY_FUNCTION: u16 = 0xFFFF;
}

bits! {
    pub struct DriveAddress: u32 {
        multiplied_port: u16 = 0..=15,
        port: u16 = 16..=31,
    }
}

impl DriveAddress {
    pub const NO_MULTIPLIER: u16 = 0xFFFF;
}

bits! {
    pub struct AudioAddress: u32 {
        function_group: u16 = 0..=15,
        codec: u16 = 16..=31,
    }
}

bits! {
    pub struct SensorAddress: u64 {
        identifier: u64 = 0..=47,
        controller: u8 = 48..=51,
    }
}

bits! {
    pub struct SoundWireAddress: u64 {
        class: u8 = 0..=7,
        part: u16 = 8..=23,
        manufacturer: u16 = 24..=39,
        instance: u8 = 40..=43,
        version: u8 = 44..=47,
        link: u8 = 48..=51,
    }
}

interface! {
    Device {
        address<'machine, Address>() -> Address = b"_ADR",
    }
}
