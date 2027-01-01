// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of serial bus ports: connectors, their kinds and features, and the power they carry.

use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::platform::port::{
    ConnectorKind, PortCapabilities, PowerDelivery, PowerDeliveryFlags, PowerDeliveryRevision,
    PowerRole, ReversibleFeatures,
};
use acpi::machine::sequence::Sequence;

use crate::{answers, codes, declares, name, positions};

const DELIVERY: PowerDelivery<'_> = PowerDelivery {
    revision: PowerDeliveryRevision { minor: 1, major: 3 },
    flags: PowerDeliveryFlags {
        role: PowerRole::EitherPreferringSource,
        has_programmable_supply: true,
    },
    source_objects: Sequence::new(&[0x0801_912C, 0x0002_D12C]),
    sink_objects: Sequence::new(&[0x0001_905A]),
};

#[test]
fn ports_have_connectors() {
    let capabilities = PortCapabilities {
        is_connectable: true,
        connector: ConnectorKind::ReversibleWithSwitch,
        reversible_features: ReversibleFeatures {
            retimer_count: 2,
            tunnels_express: true,
            has_display_port_mode: true,
            has_serial_bus_4: true,
            has_thunderbolt_3_mode: false,
        },
    };
    answers! {
        Device, name("_UPC", Package((0xFF_u8, 0x09_u8, 0x1E_u8, 0_u8))),
        port_capabilities() => capabilities,
    }
    declares! {
        PortCapabilities: capabilities => Package([1_u8, 9, 0x1E, 0]),
    }
    assert_eq!(ConnectorKind::from(0x0B), ConnectorKind::Unknown(0x0B));
}

#[test]
fn ports_carry_power() {
    let written = (
        0x0301_u16,
        0x0A_u8,
        Package((0x0801_912C_u32, 0x0002_D12C_u32)),
        Package((0x0001_905A_u32,)),
    );
    answers! {
        Device, name("_PDO", Package(written)),
        power_delivery() => DELIVERY,
    }
    declares! {
        PowerDelivery<'_>: DELIVERY => Package(written),
    }
}

#[test]
fn directions_without_power_may_be_left_out() {
    let source = Package((0x0801_912C_u32,));
    let delivery = PowerDelivery {
        flags: PowerDeliveryFlags {
            role: PowerRole::Source,
            has_programmable_supply: false,
        },
        source_objects: Sequence::new(&[0x0801_912C]),
        sink_objects: Sequence::default(),
        ..DELIVERY
    };
    answers! {
        Device, name("_PDO", Package((0x0301_u16, 0_u8, source))),
        power_delivery() => delivery,
    }
    answers! {
        Device, name("_PDO", Package((0x0301_u16, 0_u8, source, Package(())))),
        power_delivery() => delivery,
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        ConnectorKind: u8 {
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
        PowerRole: u8 {
            Source = 0,
            Sink = 1,
            EitherPreferringSource = 2,
            EitherPreferringSink = 3,
            Either = 4,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ReversibleFeatures {
            retimer_count = 0..=1,
            tunnels_express = 2,
            has_display_port_mode = 3,
            has_serial_bus_4 = 4,
            has_thunderbolt_3_mode = 5,
        }
        PowerDeliveryRevision {
            minor = 0..=7,
            major = 8..=15,
        }
        PowerDeliveryFlags {
            role = 0..=2,
            has_programmable_supply = 3,
        }
    }
}
