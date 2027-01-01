// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the resource director table: domains and all the structures inside them.

use acpi::foundation::address::PeripheralStep;
use acpi::foundation::list::List;
use acpi::table::processor::allocation::{
    DeviceAgent, DeviceAgents, DeviceBandwidthMonitoring, DeviceCacheAllocation,
    DeviceCacheMonitoring, DevicePath, DirectorStructure, DomainStructure, ManagementDomain,
    ProcessorAgents, ProcessorBandwidthAllocation, ProcessorBandwidthMonitoring,
    ProcessorCacheMonitoring, ResourceDirector, StandardAllocation,
};

use crate::{assert_table, seal, wire};

fn encoded_agents() -> Vec<u8> {
    wire![
        [1_u16, 16, 0, 7].map(u16::to_le_bytes).concat(),
        1_u32,
        2_u32,
        [2_u16, 24, 0, 7].map(u16::to_le_bytes).concat(),
        [1_u8, 10, 1, 0, 0, 2, 3, 4, 5, 6],
        [2_u8, 6, 0, 0, 0, 7],
    ]
}

fn encoded_monitoring() -> Vec<u8> {
    wire![
        [3_u16, 48, 0, 0].map(u16::to_le_bytes).concat(),
        1_u32,
        [2_u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        3_u64,
        4_u32,
        5_u16,
        6_u16,
        7_u64,
        [4_u16, 64, 0, 0].map(u16::to_le_bytes).concat(),
        1_u32,
        [2_u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        3_u64,
        4_u32,
        5_u8,
        6_u64,
        [0_u8; 7],
        2_u32,
        8_u32,
        9_u32,
    ]
}

fn encoded_registers() -> Vec<u8> {
    wire![
        [5_u16, 48, 0, 1].map(u16::to_le_bytes).concat(),
        [2_u8, 0, 0, 0, 0, 0, 0, 0],
        3_u64,
        4_u64,
        5_u64,
        6_u32,
        7_u32,
        [6_u16, 4].map(u16::to_le_bytes).concat(),
        [7_u16, 48, 0, 0].map(u16::to_le_bytes).concat(),
        1_u32,
        [2_u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        3_u64,
        4_u32,
        5_u16,
        6_u16,
        7_u64,
        [8_u16, 68, 0, 0].map(u16::to_le_bytes).concat(),
        1_u32,
        [2_u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        3_u64,
        4_u32,
        [5_u16, 6, 7, 8].map(u16::to_le_bytes).concat(),
        [0_u8, 0, 0, 0, 0, 0, 0, 9],
        10_u64,
        1_u32,
        11_u32,
        [9_u16, 4].map(u16::to_le_bytes).concat(),
        [10_u16, 40, 0, 0].map(u16::to_le_bytes).concat(),
        1_u32,
        2_u32,
        [3_u8, 0, 0, 0, 0, 0, 0, 0],
        4_u64,
        5_u32,
        6_u16,
        7_u16,
    ]
}

fn structures<'data>(
    controllers: &'data [u32],
    devices: &'data [DeviceAgent<'data>],
) -> [DomainStructure<'data>; 10] {
    [
        DomainStructure::Processors(ProcessorAgents {
            domain: 7,
            controllers: List::new(controllers),
        }),
        DomainStructure::Devices(DeviceAgents {
            domain: 7,
            devices: List::new(devices),
        }),
        DomainStructure::ProcessorCacheMonitoring(ProcessorCacheMonitoring {
            flags: 1,
            index_function: 2,
            address: 3,
            size: 4,
            clump_size: 5,
            clump_stride: 6,
            scale: 7,
        }),
        DomainStructure::ProcessorBandwidthMonitoring(ProcessorBandwidthMonitoring {
            flags: 1,
            index_function: 2,
            address: 3,
            size: 4,
            counter_width: 5,
            scale: 6,
            corrections: List::new(&[8, 9]),
        }),
        DomainStructure::ProcessorBandwidthAllocation(ProcessorBandwidthAllocation {
            flags: 1,
            index_function: 2,
            optimal_address: 3,
            minimum_address: 4,
            maximum_address: 5,
            size: 6,
            control_range: 7,
        }),
        DomainStructure::ProcessorCacheAllocation(StandardAllocation {}),
        DomainStructure::DeviceCacheMonitoring(DeviceCacheMonitoring {
            flags: 1,
            index_function: 2,
            address: 3,
            size: 4,
            offset: 5,
            clump_size: 6,
            scale: 7,
        }),
        DomainStructure::DeviceBandwidthMonitoring(DeviceBandwidthMonitoring {
            flags: 1,
            index_function: 2,
            address: 3,
            size: 4,
            total_offset: 5,
            miss_offset: 6,
            total_clump: 7,
            miss_clump: 8,
            counter_width: 9,
            scale: 10,
            corrections: List::new(&[11]),
        }),
        DomainStructure::DeviceBandwidthAllocation(StandardAllocation {}),
        DomainStructure::DeviceCacheAllocation(DeviceCacheAllocation {
            flags: 1,
            contention_mask: 2,
            index_function: 3,
            address: 4,
            size: 5,
            offset: 6,
            block_size: 7,
        }),
    ]
}

#[test]
fn domains_hold_every_structure() {
    let controllers = [1, 2];
    let steps = [
        PeripheralStep {
            device: 3,
            function: 4,
        },
        PeripheralStep {
            device: 5,
            function: 6,
        },
    ];
    let devices = [
        DeviceAgent::Endpoint(DevicePath {
            segment: 1,
            start_bus: 2,
            steps: List::new(&steps),
        }),
        DeviceAgent::Hierarchy(DevicePath {
            segment: 0,
            start_bus: 7,
            steps: List::default(),
        }),
    ];
    let structures = structures(&controllers, &devices);
    let domains = [
        DirectorStructure::Domain(ManagementDomain {
            flags: 1,
            device_cache_slices: 2,
            device_cache_sets: 3,
            device_cache_ways: 4,
            identifier: 7,
            maximum_monitor: 255,
            control_address: 0xF000,
            control_pages: 2,
            structures: List::new(&structures),
        }),
        DirectorStructure::Unknown {
            kind: 11,
            data: &[11, 0, 4, 0],
        },
    ];
    let inner = wire![encoded_agents(), encoded_monitoring(), encoded_registers()];
    let length = u16::try_from(inner.len() + 34).unwrap();
    let content = wire![
        15_u32,
        [0_u8; 24],
        0_u16,
        length,
        1_u16,
        2_u16,
        [3_u8, 4],
        0_u64,
        7_u16,
        255_u32,
        0xF000_u64,
        2_u16,
        inner,
        [11_u8, 0, 4, 0],
    ];
    let expected = ResourceDirector {
        maximum_service_classes: 15,
        domains: List::new(&domains),
    };
    assert_table(&expected, &seal(*b"ERDT", 1, &content));
}
