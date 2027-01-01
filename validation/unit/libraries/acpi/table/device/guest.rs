// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the translation table of virtual machines.

use acpi::foundation::address::PeripheralAddress;
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::table::device::guest::{
    VirtualExpressRange, VirtualExpressUnit, VirtualMemoryEndpoint, VirtualMemoryUnit,
    VirtualTranslation, VirtualTranslationNode,
};
use acpi::table::system::header::Table;

use crate::{assert_table, seal, wire};

#[test]
fn endpoints_refer_to_units() {
    let nodes = [
        VirtualTranslationNode::ExpressUnit(VirtualExpressUnit {
            segment: 0,
            location: PeripheralAddress {
                function: 0,
                device: 2,
                bus: 0,
            },
        }),
        VirtualTranslationNode::ExpressRange(VirtualExpressRange {
            first_endpoint: 0x18,
            first_segment: 0,
            last_segment: 0,
            first_address: PeripheralAddress {
                function: 0,
                device: 3,
                bus: 0,
            },
            last_address: PeripheralAddress {
                function: 7,
                device: 31,
                bus: 255,
            },
            output: 48,
        }),
        VirtualTranslationNode::MemoryEndpoint(VirtualMemoryEndpoint {
            endpoint: 1,
            address: 0x1000,
            output: 88,
        }),
        VirtualTranslationNode::MemoryUnit(VirtualMemoryUnit { address: 0x2000 }),
    ];
    let content = wire![
        4_u16,
        48_u16,
        0_u64,
        [3_u8, 0, 16, 0],
        0_u16,
        0x10_u16,
        0_u64,
        [1_u8, 0, 24, 0],
        0x18_u32,
        0_u32,
        0x18_u16,
        0xFFFF_u16,
        48_u16,
        [0_u8; 6],
        [2_u8, 0, 24, 0],
        1_u32,
        0x1000_u64,
        88_u16,
        [0_u8; 6],
        [4_u8, 0, 16, 0],
        0_u32,
        0x2000_u64,
    ];
    let expected = VirtualTranslation {
        nodes: List::new(&nodes),
    };
    let bytes = seal(*b"VIOT", 0, &content);
    assert_table(&expected, &bytes);
    let table = Table::<VirtualTranslation<'_>>::parse(&bytes).unwrap();
    for topology in [expected, table.content] {
        assert_eq!(topology.resolve(48), Ok(nodes[0]));
        assert!(topology.references().eq([48, 64, 88, 112].map(Ok)));
        assert_eq!(topology.resolve(0), Err(Error::IndexOutOfBounds));
    }
}
