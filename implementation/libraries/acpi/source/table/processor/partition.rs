// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The memory partitioning table (MPAM), which ties resources to their controllers.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::foundation::variant::variants;
use crate::table::system::header::Description;

record! {
    pub struct MemoryPartitioning<'data> {
        components: List<'data, SystemComponent<'data>>,
    }
}

impl<'data> Description<'data> for MemoryPartitioning<'data> {
    const SIGNATURE: [u8; 4] = *b"MPAM";
    const REVISION: u8 = 1;
}

record! {
    pub struct SystemComponent<'data> in Span<u16, 0> {
        _: 2,
        interface: ComponentInterface,
        _: 1,
        identifier: u32,
        address: u64,
        size: u32,
        overflow: ComponentInterrupt,
        error: ComponentInterrupt,
        maximum_busy_microseconds: u32,
        hardware_identifier: [u8; 8],
        instance: u32,
        let count: u32 = resources,
        resources: List<'data, PartitionedResource<'data>>[count],
        interconnects: &'data [u8],
    }
}

enumeration! {
    pub enum ComponentInterface: u8 {
        MemoryMapped = 0x00,
        CommunicationChannel = 0x0A,
    }
}

record! {
    pub struct ComponentInterrupt {
        interrupt: u32,
        flags: ComponentInterruptFlags,
        _: 4,
        affinity: u32,
    }
}

bits! {
    pub struct ComponentInterruptFlags: u32 {
        is_edge_triggered: bool = 0,
        wiring: u8 = 1..=2,
        is_affine_to_container: bool = 3,
        has_affinity: bool = 4,
    }
}

record! {
    pub struct PartitionedResource<'data> {
        identifier: u32,
        instance_selector: u8,
        _: 2,
        let kind: u8 = location,
        location: ResourceLocation<'data>[kind within 12],
        let count: u32 = dependencies,
        dependencies: List<'data, FunctionalDependency>[count],
    }
}

variants! {
    pub enum ResourceLocation<'data> {
        ProcessorCache(ResourceReference) = 0,
        Memory(ResourceReference) = 1,
        MemoryManagementUnit(ResourceReference) = 2,
        MemoryCache(MemoryCacheReference) = 3,
        Device(DeviceReference) = 4,
        Interconnect(ResourceReference) = 5,
    }
}

record! {
    pub struct ResourceReference {
        reference: u64,
        _: 4,
    }
}

record! {
    pub struct MemoryCacheReference {
        _: 7,
        level: u8,
        proximity_domain: u32,
    }
}

record! {
    pub struct DeviceReference {
        hardware_identifier: [u8; 8],
        unique_identifier: u32,
    }
}

record! {
    pub struct FunctionalDependency {
        producer: u32,
        _: 4,
    }
}
