// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the management controller tables.

use acpi::foundation::address::{AddressSpace, GenericAddress, PeripheralPosition};
use acpi::table::firmware::management::{
    ManagementController, ManagementInterrupts, ManagementLocation, ServiceProcessor,
    ServiceProcessorKind,
};

use crate::{assert_table, codes, register, seal, wire};

const INTERRUPTS: ManagementInterrupts = ManagementInterrupts {
    has_event: false,
    has_interrupt: true,
};

#[test]
fn service_processors_are_located() {
    let expected = ServiceProcessor {
        kind: ServiceProcessorKind::KeyboardStyle,
        specification: 0x0200,
        interrupts: INTERRUPTS,
        event: 0,
        interrupt: 9,
        register: GenericAddress {
            space: AddressSpace::SystemPort,
            width: 8,
            address: 0xCA2,
            ..GenericAddress::ABSENT
        },
        location: ManagementLocation::Peripheral(PeripheralPosition {
            segment: 0,
            bus: 3,
            device: 4,
            function: 5,
        }),
    };
    let content = wire![
        [1_u8, 1],
        0x0200_u16,
        [2_u8, 0, 0, 1],
        9_u32,
        register(1, 8, 0, 0, 0xCA2),
        [0_u8, 3, 4, 5],
        0_u8,
    ];
    assert_table(&expected, &seal(*b"SPMI", 5, &content));
}

#[test]
fn host_interfaces_are_located() {
    let expected = ManagementController {
        kind: 2,
        protocol: 1,
        protocol_data: 3,
        interrupts: INTERRUPTS,
        event: 4,
        interrupt: 5,
        register: GenericAddress::ABSENT,
        location: ManagementLocation::Identifier(6),
    };
    let content = wire![
        [2_u8, 1],
        3_u64,
        [2_u8, 4, 0],
        5_u32,
        register(0, 0, 0, 0, 0),
        6_u32,
    ];
    assert_table(&expected, &seal(*b"MCHI", 1, &content));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        ServiceProcessorKind: u8 {
            KeyboardStyle = 1,
            ManagementChip = 2,
            BlockTransfer = 3,
            SystemManagementBus = 4,
        }
    }
}
