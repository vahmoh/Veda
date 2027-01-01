// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The resource director technology table (ERDT), which divides caches and bandwidth.

use crate::foundation::address::PeripheralStep;
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

record! {
    pub struct ResourceDirector<'data> {
        maximum_service_classes: u32,
        _: 24,
        domains: List<'data, DirectorStructure<'data>>,
    }
}

impl<'data> Description<'data> for ResourceDirector<'data> {
    const SIGNATURE: [u8; 4] = *b"ERDT";
    const REVISION: u8 = 1;
}

tagged! {
    pub enum DirectorStructure<'data> in Frame<u16, 0, u16> {
        Domain(ManagementDomain<'data>) = 0,
    }
}

tagged! {
    pub enum DomainStructure<'data> in Frame<u16, 0, u16> {
        Processors(ProcessorAgents<'data>) = 1,
        Devices(DeviceAgents<'data>) = 2,
        ProcessorCacheMonitoring(ProcessorCacheMonitoring) = 3,
        ProcessorBandwidthMonitoring(ProcessorBandwidthMonitoring<'data>) = 4,
        ProcessorBandwidthAllocation(ProcessorBandwidthAllocation) = 5,
        ProcessorCacheAllocation(StandardAllocation) = 6,
        DeviceCacheMonitoring(DeviceCacheMonitoring) = 7,
        DeviceBandwidthMonitoring(DeviceBandwidthMonitoring<'data>) = 8,
        DeviceBandwidthAllocation(StandardAllocation) = 9,
        DeviceCacheAllocation(DeviceCacheAllocation) = 10,
    }
}

record! {
    pub struct ManagementDomain<'data> {
        _: 4,
        flags: u16,
        device_cache_slices: u16,
        device_cache_sets: u8,
        device_cache_ways: u8,
        _: 8,
        identifier: u16,
        maximum_monitor: u32,
        control_address: u64,
        control_pages: u16,
        structures: List<'data, DomainStructure<'data>>,
    }
}

record! {
    pub struct ProcessorAgents<'data> {
        _: 6,
        domain: u16,
        controllers: List<'data, u32>,
    }
}

record! {
    pub struct DeviceAgents<'data> {
        _: 6,
        domain: u16,
        devices: List<'data, DeviceAgent<'data>>,
    }
}

tagged! {
    pub enum DeviceAgent<'data> in Frame<u8, 0, u8> {
        Endpoint(DevicePath<'data>) = 1,
        Hierarchy(DevicePath<'data>) = 2,
    }
}

record! {
    pub struct DevicePath<'data> {
        _: 2,
        segment: u16,
        _: 1,
        start_bus: u8,
        steps: List<'data, PeripheralStep>,
    }
}

record! {
    pub struct ProcessorCacheMonitoring {
        _: 8,
        flags: u32,
        index_function: u8,
        _: 11,
        address: u64,
        size: u32,
        clump_size: u16,
        clump_stride: u16,
        scale: u64,
    }
}

record! {
    pub struct ProcessorBandwidthMonitoring<'data> {
        _: 8,
        flags: u32,
        index_function: u8,
        _: 11,
        address: u64,
        size: u32,
        counter_width: u8,
        scale: u64,
        _: 7,
        let count: u32 = corrections,
        corrections: List<'data, u32>[count],
    }
}

record! {
    pub struct ProcessorBandwidthAllocation {
        _: 6,
        flags: u16,
        index_function: u8,
        _: 7,
        optimal_address: u64,
        minimum_address: u64,
        maximum_address: u64,
        size: u32,
        control_range: u32,
    }
}

record! {
    pub struct StandardAllocation {
        _: 4,
    }
}

record! {
    pub struct DeviceCacheMonitoring {
        _: 8,
        flags: u32,
        index_function: u8,
        _: 11,
        address: u64,
        size: u32,
        offset: u16,
        clump_size: u16,
        scale: u64,
    }
}

record! {
    pub struct DeviceBandwidthMonitoring<'data> {
        _: 8,
        flags: u32,
        index_function: u8,
        _: 11,
        address: u64,
        size: u32,
        total_offset: u16,
        miss_offset: u16,
        total_clump: u16,
        miss_clump: u16,
        _: 7,
        counter_width: u8,
        scale: u64,
        let count: u32 = corrections,
        corrections: List<'data, u32>[count],
    }
}

record! {
    pub struct DeviceCacheAllocation {
        _: 8,
        flags: u32,
        contention_mask: u32,
        index_function: u8,
        _: 7,
        address: u64,
        size: u32,
        offset: u16,
        block_size: u16,
    }
}
