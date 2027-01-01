// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the compute express link discovery table.

use acpi::foundation::address::PeripheralAddress;
use acpi::foundation::list::List;
use acpi::table::memory::link::{
    InterleaveArithmetic, InterleaveGranularity, InterleaveWays, LinkDiscovery, LinkHostBridge,
    LinkInterleaveArithmetic, LinkMemoryWindow, LinkPortAssociation, LinkProtocol, LinkStructure,
    LinkVersion, LinkWindowRestrictions,
};

use crate::{assert_table, codes, seal, wire};

#[test]
fn every_structure_survives_the_trip() {
    let (targets, maps) = ([6, 7], [0x2100, 0x4200]);
    let structures = [
        LinkStructure::HostBridge(LinkHostBridge {
            identifier: 6,
            version: LinkVersion::Second,
            address: 0x1_0000_0000,
            length: 0x1_0000,
        }),
        LinkStructure::MemoryWindow(LinkMemoryWindow {
            address: 0x10_0000_0000,
            length: 0x10_0000_0000,
            ways: InterleaveWays::Two,
            arithmetic: InterleaveArithmetic::ExclusiveOr,
            granularity: InterleaveGranularity::Bytes4096,
            restrictions: LinkWindowRestrictions {
                allows_host_only_coherency: true,
                allows_persistent_memory: true,
                allows_back_invalidation: true,
                ..LinkWindowRestrictions::default()
            },
            throttling_group: 1,
            targets: List::new(&targets),
        }),
        LinkStructure::InterleaveArithmetic(LinkInterleaveArithmetic {
            granularity: 4,
            maps: List::new(&maps),
        }),
        LinkStructure::PortAssociation(LinkPortAssociation {
            segment: 1,
            address: PeripheralAddress {
                function: 3,
                device: 2,
                bus: 1,
            },
            protocol: LinkProtocol::CacheMemory,
            register_address: 0x2000,
        }),
        LinkStructure::Unknown {
            kind: 4,
            data: &[4, 0, 8, 0, 1, 0, 0, 0],
        },
    ];
    let content = wire![
        [0_u8, 0],
        32_u16,
        6_u32,
        1_u32,
        0_u32,
        0x1_0000_0000_u64,
        0x1_0000_u64,
        [1_u8, 0],
        44_u16,
        0_u32,
        0x10_0000_0000_u64,
        0x10_0000_0000_u64,
        [1_u8, 1, 0, 0],
        4_u32,
        0x2A_u16,
        1_u16,
        6_u32,
        7_u32,
        [2_u8, 0, 24, 0, 0, 0, 4, 2],
        0x2100_u64,
        0x4200_u64,
        [3_u8, 0, 17, 0, 1, 0, 0x13, 1, 1],
        0x2000_u64,
        [4_u8, 0, 8, 0, 1, 0, 0, 0],
    ];
    let expected = LinkDiscovery {
        structures: List::new(&structures),
    };
    assert_table(&expected, &seal(*b"CEDT", 1, &content));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        InterleaveWays: u8 {
            One = 0,
            Two = 1,
            Four = 2,
            Eight = 3,
            Sixteen = 4,
            Three = 8,
            Six = 9,
            Twelve = 10,
        }
        InterleaveGranularity: u32 {
            Bytes256 = 0,
            Bytes512 = 1,
            Bytes1024 = 2,
            Bytes2048 = 3,
            Bytes4096 = 4,
            Bytes8192 = 5,
            Bytes16384 = 6,
        }
    }
}
