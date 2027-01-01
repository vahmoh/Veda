// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the trusted computing table on clients and servers.

use acpi::foundation::address::{GenericAddress, PeripheralPosition};
use acpi::table::security::alliance::{
    AllianceClient, AllianceDeviceFlags, AllianceInterruptFlags, AllianceModule, AlliancePlatform,
    AllianceServer,
};

use crate::{assert_table, register, seal, wire};

#[test]
fn clients_only_have_a_log() {
    let expected = AllianceModule {
        platform: AlliancePlatform::Client(AllianceClient {
            minimum_log_length: 0x1_0000,
            log_address: 0x7FFF_0000,
        }),
    };
    let content = wire![0_u16, 0x1_0000_u32, 0x7FFF_0000_u64];
    assert_table(&expected, &seal(*b"TCPA", 2, &content));
}

#[test]
fn servers_describe_the_chip() {
    let expected = AllianceModule {
        platform: AlliancePlatform::Server(AllianceServer {
            minimum_log_length: 1,
            log_address: 2,
            specification: 0x0120,
            device: AllianceDeviceFlags {
                is_peripheral: true,
                is_configured_by_bus: false,
                has_configuration_address: true,
            },
            interrupts: AllianceInterruptFlags {
                is_edge_triggered: true,
                is_active_low: true,
                has_event: false,
                has_interrupt: true,
            },
            event: 3,
            interrupt: 4,
            base: GenericAddress {
                address: 5,
                ..GenericAddress::ABSENT
            },
            configuration: GenericAddress {
                address: 6,
                ..GenericAddress::ABSENT
            },
            position: PeripheralPosition {
                segment: 7,
                bus: 8,
                device: 9,
                function: 1,
            },
        }),
    };
    let content = wire![
        1_u16,
        0_u16,
        1_u64,
        2_u64,
        0x0120_u16,
        [5_u8, 0xB, 3, 0, 0, 0],
        4_u32,
        register(0, 0, 0, 0, 5),
        0_u32,
        register(0, 0, 0, 0, 6),
        [7_u8, 8, 9, 1],
    ];
    assert_table(&expected, &seal(*b"TCPA", 2, &content));
}
