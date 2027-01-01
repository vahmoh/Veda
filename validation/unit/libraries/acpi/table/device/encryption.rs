// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the key programming table.

use acpi::foundation::address::PeripheralFunction;
use acpi::foundation::list::List;
use acpi::table::device::encryption::{
    KeyProgramming, KeyProtocol, KeyRootPort, KeyStructure, KeyUnit, KeyUnitFlags,
};

use crate::{assert_table, seal, wire};

#[test]
fn units_serve_root_ports() {
    let ports = [KeyRootPort {
        segment: 1,
        bus: 2,
        function: PeripheralFunction {
            function: 4,
            device: 3,
        },
    }];
    let structures = [KeyStructure::Unit(KeyUnit {
        protocol: KeyProtocol::ComputeExpressLink,
        version: 1,
        flags: KeyUnitFlags {
            is_usable_by_trusted_guests: true,
        },
        address: 0x5000,
        ports: List::new(&ports),
    })];
    let content = wire![
        0_u32,
        [0_u8, 0, 20, 0, 2, 1, 1, 1],
        0x5000_u64,
        1_u16,
        [2_u8, 0x1C],
    ];
    let expected = KeyProgramming {
        structures: List::new(&structures),
    };
    assert_table(&expected, &seal(*b"KEYP", 1, &content));
}
