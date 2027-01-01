// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The quality of service table (RQSC), which ties controllers to resources on RISC-V.

use crate::foundation::address::{GenericAddress, PeripheralAddress};
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::foundation::variant::variants;
use crate::table::system::header::Description;

record! {
    pub struct ServiceQuality<'data> {
        let count: u32 = controllers,
        controllers: List<'data, QualityController<'data>>[count],
    }
}

impl<'data> Description<'data> for ServiceQuality<'data> {
    const SIGNATURE: [u8; 4] = *b"RQSC";
    const REVISION: u8 = 1;
}

record! {
    pub struct QualityController<'data> in Span<u16, 2> {
        kind: QualityControllerKind,
        _: 3,
        address: GenericAddress,
        resource_controls: u16,
        monitoring_controls: u16,
        flags: QualityControllerFlags,
        let count: u16 = resources,
        resources: List<'data, QualityResource<'data>>[count],
    }
}

enumeration! {
    pub enum QualityControllerKind: u8 {
        Capacity = 0,
        Bandwidth = 1,
    }
}

bits! {
    pub struct QualityControllerFlags: u16 {
        allows_empty_allocations: bool = 0,
        vendor: u8 = 8..=15,
    }
}

record! {
    pub struct QualityResource<'data> in Span<u16, 2> {
        let kind: u8 = details,
        _: 4,
        vendor_flags: u8,
        _: 1,
        let identity_kind: u8 = identity,
        identity: QualityIdentity<'data>[identity_kind within 12],
        details: QualityDetails<'data>[kind],
    }
}

variants! {
    pub enum QualityIdentity<'data> {
        ProcessorCache(ProcessorCacheIdentity) = 0,
        MemoryRange(MemoryRangeIdentity) = 1,
        MemorySideCache(MemorySideCacheIdentity) = 2,
        Device(DeviceIdentity) = 3,
        Peripheral(PeripheralIdentity) = 4,
    }
}

record! {
    pub struct ProcessorCacheIdentity {
        cache: u32,
        _: 8,
    }
}

record! {
    pub struct MemoryRangeIdentity {
        proximity_domain: u32,
        _: 8,
    }
}

record! {
    pub struct MemorySideCacheIdentity {
        proximity_domain: u32,
        _: 4,
        level: u32,
    }
}

record! {
    pub struct DeviceIdentity {
        hardware_identifier: [u8; 8],
        unique_identifier: u32,
    }
}

record! {
    pub struct PeripheralIdentity {
        address: PeripheralAddress,
        segment: u16,
        _: 8,
    }
}

variants! {
    pub enum QualityDetails<'data> {
        Cache(()) = 0,
        Memory(MemoryBandwidth) = 1,
    }
}

record! {
    pub struct MemoryBandwidth {
        bytes_per_second_per_block: Option<u64>,
    }
}
