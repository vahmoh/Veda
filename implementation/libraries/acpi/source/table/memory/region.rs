// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The memory range and region mapping table (MRRM), which attaches regions to ranges.

use crate::foundation::bits::bits;
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

record! {
    pub struct MemoryRegions<'data> {
        maximum_regions: u8,
        flags: MemoryRegionFlags,
        _: 26,
        structures: List<'data, MemoryRegionStructure<'data>>,
    }
}

impl<'data> Description<'data> for MemoryRegions<'data> {
    const SIGNATURE: [u8; 4] = *b"MRRM";
    const REVISION: u8 = 1;
}

bits! {
    pub struct MemoryRegionFlags: u8 {
        is_assigned_by_system: bool = 0,
    }
}

tagged! {
    pub enum MemoryRegionStructure<'data> in Frame<u16, 0, u16> {
        Range(MemoryRegionRange<'data>) = 0,
    }
}

record! {
    pub struct MemoryRegionRange<'data> {
        _: 8,
        address: u64,
        length: u64,
        validity: MemoryRegionValidity,
        local_region: u8,
        remote_region: u8,
        _: 4,
        registers: &'data [u8],
    }
}

bits! {
    pub struct MemoryRegionValidity: u16 {
        has_local_region: bool = 0,
        has_remote_region: bool = 1,
    }
}
