// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the translation graph on RISC-V.

use acpi::foundation::address::PeripheralAddress;
use acpi::foundation::list::List;
use acpi::foundation::text::Text;
use acpi::foundation::writer::Writer;
use acpi::table::device::mapping::{
    MappingNode, MappingPlatformDevice, MappingRootComplex, MappingRootComplexFlags,
    MappingTopology, MappingUnit, MappingUnitFlags, MappingWire, MappingWireFlags, SourceMapping,
    SourceMappingFlags,
};
use acpi::table::system::header::Table;

use crate::{assert_table, encode, seal, wire};

fn encoded_nodes() -> Vec<u8> {
    let mapping = wire![0_u32, 0x1_0000_u32, 0_u32, 48_u32, 2_u32];
    wire![
        3_u32,
        48_u32,
        0_u32,
        [0_u8, 1],
        56_u16,
        0_u16,
        1_u16,
        b"RSCV0004",
        0x300_0000_u64,
        3_u32,
        2_u32,
        3_u16,
        8_u16,
        2_u16,
        40_u16,
        36_u32,
        3_u32,
        0_u64,
        [1_u8, 1],
        40_u16,
        0_u16,
        2_u16,
        3_u32,
        0_u16,
        0_u16,
        20_u16,
        1_u16,
        mapping.clone(),
        [2_u8, 1],
        44_u16,
        0_u16,
        3_u16,
        24_u16,
        1_u16,
        b"\\_SB.DMA\0",
        [0_u8; 3],
        mapping,
    ]
}

#[test]
fn every_node_survives_the_trip() {
    let wires = [
        MappingWire {
            interrupt: 36,
            flags: MappingWireFlags {
                is_level_triggered: true,
                is_active_high: true,
            },
        },
        MappingWire::default(),
    ];
    let mappings = [SourceMapping {
        first_source: 0,
        count: 0x1_0000,
        first_destination: 0,
        destination: 48,
        flags: SourceMappingFlags {
            needs_translation_services: false,
            needs_page_requests: true,
        },
    }];
    let nodes = [
        MappingNode::Unit(MappingUnit {
            identifier: 1,
            hardware_identifier: *b"RSCV0004",
            address: 0x300_0000,
            flags: MappingUnitFlags {
                is_express_device: true,
                has_domain: true,
            },
            domain: 2,
            segment: 3,
            location: PeripheralAddress {
                function: 0,
                device: 1,
                bus: 0,
            },
            wires: List::new(&wires),
            ..MappingUnit::default()
        }),
        MappingNode::RootComplex(MappingRootComplex {
            identifier: 2,
            flags: MappingRootComplexFlags {
                has_translation_services: true,
                has_page_requests: true,
            },
            segment: 0,
            mappings: List::new(&mappings),
            ..MappingRootComplex::default()
        }),
        MappingNode::PlatformDevice(MappingPlatformDevice {
            identifier: 3,
            path: Text::from("\\_SB.DMA"),
            mappings: List::new(&mappings),
            ..MappingPlatformDevice::default()
        }),
    ];
    let content = encoded_nodes();
    let expected = MappingTopology {
        nodes: List::new(&nodes),
    };
    let bytes = seal(*b"RIMT", 1, &content);
    assert_table(&expected, &bytes);
    let mut memory = [0; 400];
    let mut writer = Writer::new(&mut memory);
    writer.append(&[1]).unwrap();
    writer.write(&nodes[2]).unwrap();
    assert_eq!(writer.finish()[1..], encode(&nodes[2]));
    let table = Table::<MappingTopology<'_>>::parse(&bytes).unwrap();
    for topology in [expected, table.content] {
        assert_eq!(topology.references().nth(1), Some(Ok(104)));
        assert_eq!(topology.resolve(48), Ok(nodes[0]));
    }
}
