// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the memory partitioning table: components, resources, locations and dependencies.

use acpi::foundation::list::List;
use acpi::table::processor::partition::{
    ComponentInterface, ComponentInterrupt, ComponentInterruptFlags, DeviceReference,
    FunctionalDependency, MemoryCacheReference, MemoryPartitioning, PartitionedResource,
    ResourceLocation, ResourceReference, SystemComponent,
};

use crate::{assert_encoding, assert_table, positions, refuse, seal, wire};

fn encoded_components() -> Vec<u8> {
    wire![
        188_u16,
        [0_u8, 0],
        1_u32,
        0x1000_u64,
        0x4000_u32,
        40_u32,
        0x19_u32,
        0_u32,
        7_u32,
        [0_u8; 16],
        100_u32,
        b"ARMHABCD",
        9_u32,
        4_u32,
        10_u32,
        [0_u8; 4],
        0x55_u64,
        0_u32,
        2_u32,
        1_u32,
        0_u32,
        2_u32,
        0_u32,
        11_u32,
        [1_u8, 0, 0, 3],
        [0_u8, 0, 0, 0, 0, 0, 0, 2],
        3_u32,
        0_u32,
        12_u32,
        [2_u8, 0, 0, 4],
        b"ARMH0001",
        4_u32,
        0_u32,
        13_u32,
        [3_u8, 0, 0, 0xFF],
        b"twelve bytes",
        0_u32,
        b"tail",
        72_u16,
        [0x0A_u8, 0],
        [0_u8; 68],
    ]
}

#[test]
fn components_own_resources() {
    let dependencies = [
        FunctionalDependency { producer: 1 },
        FunctionalDependency { producer: 2 },
    ];
    let resources = [
        PartitionedResource {
            identifier: 10,
            instance_selector: 0,
            location: ResourceLocation::ProcessorCache(ResourceReference { reference: 0x55 }),
            dependencies: List::new(&dependencies),
        },
        PartitionedResource {
            identifier: 11,
            instance_selector: 1,
            location: ResourceLocation::MemoryCache(MemoryCacheReference {
                level: 2,
                proximity_domain: 3,
            }),
            dependencies: List::default(),
        },
        PartitionedResource {
            identifier: 12,
            instance_selector: 2,
            location: ResourceLocation::Device(DeviceReference {
                hardware_identifier: *b"ARMH0001",
                unique_identifier: 4,
            }),
            dependencies: List::default(),
        },
        PartitionedResource {
            identifier: 13,
            instance_selector: 3,
            location: ResourceLocation::Unknown {
                kind: 0xFF,
                data: b"twelve bytes",
            },
            dependencies: List::default(),
        },
    ];
    let components = [
        SystemComponent {
            interface: ComponentInterface::MemoryMapped,
            identifier: 1,
            address: 0x1000,
            size: 0x4000,
            overflow: ComponentInterrupt {
                interrupt: 40,
                flags: ComponentInterruptFlags {
                    is_edge_triggered: true,
                    wiring: 0,
                    is_affine_to_container: true,
                    has_affinity: true,
                },
                affinity: 7,
            },
            error: ComponentInterrupt::default(),
            maximum_busy_microseconds: 100,
            hardware_identifier: *b"ARMHABCD",
            instance: 9,
            resources: List::new(&resources),
            interconnects: b"tail",
        },
        SystemComponent {
            interface: ComponentInterface::CommunicationChannel,
            ..SystemComponent::default()
        },
    ];
    let content = encoded_components();
    let expected = MemoryPartitioning {
        components: List::new(&components),
    };
    assert_table(&expected, &seal(*b"MPAM", 1, &content));
}

#[test]
fn locations_are_told_by_their_kind() {
    let reference = ResourceReference { reference: 0x55 };
    for (kind, location) in [
        (0_u8, ResourceLocation::ProcessorCache(reference)),
        (1, ResourceLocation::Memory(reference)),
        (5, ResourceLocation::Interconnect(reference)),
    ] {
        let resource = PartitionedResource {
            location,
            ..PartitionedResource::default()
        };
        let bytes = wire![[0_u8; 7], kind, 0x55_u64, 0_u32, 0_u32];
        assert_encoding(&resource, &bytes);
    }
}

#[test]
fn a_location_fills_its_field_exactly() {
    let resource = PartitionedResource {
        location: ResourceLocation::Unknown {
            kind: 0xFF,
            data: b"thirteen byte",
        },
        ..PartitionedResource::default()
    };
    assert_eq!(refuse(&resource), acpi::Error::ValueOutOfRange);
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ComponentInterruptFlags {
            is_edge_triggered = 0,
            wiring = 1..=2,
            is_affine_to_container = 3,
            has_affinity = 4,
        }
    }
}
