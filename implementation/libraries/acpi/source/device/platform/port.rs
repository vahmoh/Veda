// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Serial bus ports: what can be plugged in, which connector it needs and how much power flows.

use crate::foundation::bits::{bits, enumeration};
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::package;

enumeration! {
    pub enum ConnectorKind: u8 {
        StandardA = 0x00,
        MiniatureAB = 0x01,
        ExpressCard = 0x02,
        SuperSpeedStandardA = 0x03,
        SuperSpeedStandardB = 0x04,
        SuperSpeedMicroB = 0x05,
        SuperSpeedMicroAB = 0x06,
        SuperSpeedPowerB = 0x07,
        ReversibleHighSpeed = 0x08,
        ReversibleWithSwitch = 0x09,
        ReversibleWithoutSwitch = 0x0A,
        Proprietary = 0xFF,
    }
}

bits! {
    pub struct ReversibleFeatures: u32 {
        retimer_count: u8 = 0..=1,
        tunnels_express: bool = 2,
        has_display_port_mode: bool = 3,
        has_serial_bus_4: bool = 4,
        has_thunderbolt_3_mode: bool = 5,
    }
}

package! {
    pub struct PortCapabilities {
        is_connectable: bool,
        connector: ConnectorKind,
        reversible_features: ReversibleFeatures,
        _: u8 = 0,
    }
}

bits! {
    pub struct PowerDeliveryRevision: u32 {
        minor: u8 = 0..=7,
        major: u8 = 8..=15,
    }
}

enumeration! {
    pub enum PowerRole: u8 {
        Source = 0,
        Sink = 1,
        EitherPreferringSource = 2,
        EitherPreferringSink = 3,
        Either = 4,
    }
}

bits! {
    pub struct PowerDeliveryFlags: u32 {
        role: PowerRole = 0..=2,
        has_programmable_supply: bool = 3,
    }
}

package! {
    pub struct PowerDelivery<'data> {
        revision: PowerDeliveryRevision,
        flags: PowerDeliveryFlags,
        source_objects: Sequence<'data, u32> = Sequence::default(),
        sink_objects: Sequence<'data, u32> = Sequence::default(),
    }
}

interface! {
    Device {
        port_capabilities() -> PortCapabilities = b"_UPC",
        power_delivery<'machine>() -> PowerDelivery<'machine> = b"_PDO",
    }
}
