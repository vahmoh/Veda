// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the two debug port tables.

use acpi::foundation::address::GenericAddress;
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::text::Text;
use acpi::table::diagnosis::console::SerialInterface;
use acpi::table::diagnosis::port::{
    DebugDevice, DebugInterface, DebugPort, DebugPorts, UniversalSerialBusInterface,
};

use crate::{assert_encoding, assert_table, refuse, register, seal, wire};

const FIRST: GenericAddress = GenericAddress {
    width: 8,
    address: 0x3F8,
    ..GenericAddress::ABSENT
};

#[test]
fn the_first_table_describes_one_port() {
    let expected = DebugPort {
        interface: SerialInterface::Subset16550,
        register: FIRST,
    };
    let content = wire![[1_u8, 0, 0, 0], register(0, 8, 0, 0, 0x3F8)];
    assert_table(&expected, &seal(*b"DBGP", 1, &content));
}

#[test]
fn the_second_table_describes_many_devices() {
    let registers = [FIRST, GenericAddress::ABSENT];
    let sizes = [8, 0x1000];
    let devices = [
        DebugDevice {
            revision: 0,
            interface: DebugInterface::Serial(SerialInterface::SupervisorConsole),
            registers: List::new(&registers),
            sizes: List::new(&sizes),
            name: Text::from("\\COM1"),
            data: b"private",
        },
        DebugDevice {
            interface: DebugInterface::Network { vendor: 0x8086 },
            name: Text::from("."),
            ..DebugDevice::default()
        },
    ];
    let content = wire![
        44_u32,
        2_u32,
        0_u8,
        67_u16,
        2_u8,
        6_u16,
        54_u16,
        7_u16,
        60_u16,
        0x8000_u16,
        0x15_u16,
        0_u16,
        22_u16,
        46_u16,
        register(0, 8, 0, 0, 0x3F8),
        register(0, 0, 0, 0, 0),
        8_u32,
        0x1000_u32,
        b"\\COM1\0",
        b"private",
        0_u8,
        24_u16,
        0_u8,
        2_u16,
        22_u16,
        0_u16,
        0_u16,
        0x8003_u16,
        0x8086_u16,
        0_u16,
        0_u16,
        0_u16,
        b".\0",
    ];
    let expected = DebugPorts {
        devices: List::new(&devices),
    };
    assert_table(&expected, &seal(*b"DBG2", 0, &content));
}

#[test]
fn registers_and_sizes_must_match() {
    let registers = [FIRST];
    let device = DebugDevice {
        registers: List::new(&registers),
        ..DebugDevice::default()
    };
    assert_eq!(refuse(&device), Error::ValueOutOfRange);
}

#[test]
fn interfaces_keep_unknown_kinds() {
    let interfaces = [
        (
            0x8000_u16,
            0x0003_u16,
            DebugInterface::Serial(SerialInterface::ArmPl011),
        ),
        (0x8001, 0, DebugInterface::FireWire),
        (
            0x8002,
            1,
            DebugInterface::UniversalSerialBus(UniversalSerialBusInterface::EnhancedHostController),
        ),
        (
            0x8000,
            0x1234,
            DebugInterface::Unknown {
                kind: 0x8000,
                interface: 0x1234,
            },
        ),
        (
            0x8001,
            7,
            DebugInterface::Unknown {
                kind: 0x8001,
                interface: 7,
            },
        ),
        (
            0x9000,
            1,
            DebugInterface::Unknown {
                kind: 0x9000,
                interface: 1,
            },
        ),
    ];
    for (kind, code, interface) in interfaces {
        assert_encoding(&interface, &wire![kind, code]);
    }
}
