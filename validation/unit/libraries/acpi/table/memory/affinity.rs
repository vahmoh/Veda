// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the resource affinity table: every kind of processor, memory and device.

use acpi::foundation::address::PeripheralFunction;
use acpi::foundation::list::List;
use acpi::table::memory::affinity::{
    AffinityFlags, AffinityStructure, DeviceAffinity, DeviceAffinityFlags, DeviceHandle,
    ExpressHandle, ExtendedLocalAffinity, GenericProcessorAffinity, GenericTranslatorAffinity,
    HartAffinity, LocalAffinity, MemoryAffinity, MemoryAffinityFlags, NamespaceHandle,
    ResourceAffinity,
};

use crate::{assert_table, seal, wire};

const ENABLED: AffinityFlags = AffinityFlags { is_enabled: true };

fn encoded_structures() -> Vec<u8> {
    wire![
        1_u32,
        0_u64,
        [0_u8, 16, 1, 5, 1, 0, 0, 0, 6, 2, 3, 4],
        7_u32,
        [1_u8, 40],
        1_u32,
        0_u16,
        0x1_0000_0000_u64,
        0x4000_0000_u64,
        0_u32,
        0xB_u32,
        0_u64,
        [2_u8, 24, 0, 0],
        1_u32,
        0x100_u32,
        1_u32,
        2_u32,
        0_u32,
        [3_u8, 18],
        1_u32,
        2_u32,
        1_u32,
        3_u32,
        [4_u8, 12],
        1_u32,
        0_u16,
        2_u32,
        [5_u8, 32, 0, 1],
        1_u32,
        2_u16,
        [3_u8, 0x25],
        [0_u8; 12],
        3_u32,
        0_u32,
        [6_u8, 32, 0, 0],
        1_u32,
        b"ACPI0016",
        2_u32,
        0_u32,
        0_u32,
        0_u32,
        [6_u8, 32, 0, 2],
        1_u32,
        b"sixteen bytes...",
        0_u32,
        0_u32,
        [7_u8, 20, 0, 0],
        1_u32,
        2_u32,
        1_u32,
        3_u32,
    ]
}

#[test]
fn every_structure_survives_the_trip() {
    let structures = [
        AffinityStructure::Local(LocalAffinity {
            domain: 0x0403_0201,
            controller: 5,
            extended_controller: 6,
            flags: ENABLED,
            clock_domain: 7,
        }),
        AffinityStructure::Memory(MemoryAffinity {
            domain: 1,
            address: 0x1_0000_0000,
            length: 0x4000_0000,
            flags: MemoryAffinityFlags {
                is_enabled: true,
                is_hot_pluggable: true,
                is_persistent: false,
                has_specific_purpose: true,
            },
        }),
        AffinityStructure::ExtendedLocal(ExtendedLocalAffinity {
            domain: 1,
            controller: 0x100,
            flags: ENABLED,
            clock_domain: 2,
        }),
        AffinityStructure::GenericProcessor(GenericProcessorAffinity {
            domain: 1,
            processor: 2,
            flags: ENABLED,
            clock_domain: 3,
        }),
        AffinityStructure::GenericTranslator(GenericTranslatorAffinity {
            domain: 1,
            translator: 2,
        }),
        AffinityStructure::Initiator(DeviceAffinity {
            domain: 1,
            device: DeviceHandle::Express(ExpressHandle {
                segment: 2,
                bus: 3,
                function: PeripheralFunction {
                    function: 5,
                    device: 4,
                },
            }),
            flags: DeviceAffinityFlags {
                is_enabled: true,
                has_architectural_transactions: true,
            },
        }),
        AffinityStructure::Port(DeviceAffinity {
            domain: 1,
            device: DeviceHandle::Namespace(NamespaceHandle {
                hardware_identifier: *b"ACPI0016",
                unique_identifier: 2,
            }),
            flags: DeviceAffinityFlags::default(),
        }),
        AffinityStructure::Port(DeviceAffinity {
            domain: 1,
            device: DeviceHandle::Unknown {
                kind: 2,
                data: b"sixteen bytes...",
            },
            flags: DeviceAffinityFlags::default(),
        }),
        AffinityStructure::Hart(HartAffinity {
            domain: 1,
            processor: 2,
            flags: ENABLED,
            clock_domain: 3,
        }),
    ];
    let content = encoded_structures();
    let expected = ResourceAffinity {
        structures: List::new(&structures),
    };
    assert_table(&expected, &seal(*b"SRAT", 3, &content));
}
