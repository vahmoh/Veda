// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The persistent memory table (NFIT), which maps memory modules into the address space.

use crate::foundation::bits::bits;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

pub const VOLATILE_MEMORY: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x7305_944F_FDDA_44E3_B16C_3F22_D252_E5D0);
pub const PERSISTENT_MEMORY: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x66F0_D379_B4F3_4074_AC43_0D33_18B7_8CDB);
pub const CONTROL_REGION: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x92F7_01F6_13B4_405D_910B_2993_67E8_234C);
pub const DATA_WINDOW_REGION: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x91AF_0530_5D86_470E_A6B0_0A2D_B940_8249);
pub const VOLATILE_VIRTUAL_DISK: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x77AB_535A_45FC_624B_5560_F7B2_81D1_F96E);
pub const VOLATILE_VIRTUAL_DISC: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x3D5A_BD30_4175_87CE_6D64_D2AD_E523_C4BB);
pub const PERSISTENT_VIRTUAL_DISK: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x5CEA_02C9_4D07_69D3_269F_4496_FBE0_96F9);
pub const PERSISTENT_VIRTUAL_DISC: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x0801_8188_42CD_BB48_100F_5387_D53D_ED3D);

record! {
    pub struct PersistentMemory<'data> {
        _: 4,
        structures: List<'data, PersistentStructure<'data>>,
    }
}

impl<'data> Description<'data> for PersistentMemory<'data> {
    const SIGNATURE: [u8; 4] = *b"NFIT";
    const REVISION: u8 = 1;
}

tagged! {
    pub enum PersistentStructure<'data> in Frame<u16, 0, u16> {
        Range(PersistentRange) = 0,
        Mapping(ModuleMapping) = 1,
        Interleave(ModuleInterleave<'data>) = 2,
        Management(ModuleManagement<'data>) = 3,
        ControlRegion(ControlRegion) = 4,
        DataRegion(DataRegion) = 5,
        FlushHints(FlushHints<'data>) = 6,
        Capabilities(PersistenceCapabilities) = 7,
    }
}

record! {
    pub struct PersistentRange {
        _: 4,
        index: u16,
        flags: PersistentRangeFlags,
        _: 4,
        domain: u32,
        kind: UniversallyUniqueIdentifier,
        address: u64,
        length: u64,
        attributes: u64,
        location_cookie: Option<u64>,
    }
}

bits! {
    pub struct PersistentRangeFlags: u16 {
        is_for_addition: bool = 0,
        has_domain: bool = 1,
        has_location_cookie: bool = 2,
    }
}

bits! {
    pub struct ModuleHandle: u32 {
        module: u8 = 0..=3,
        channel: u8 = 4..=7,
        controller: u8 = 8..=11,
        socket: u8 = 12..=15,
        node: u16 = 16..=27,
    }
}

record! {
    pub struct ModuleMapping {
        _: 4,
        module: ModuleHandle,
        physical_identifier: u16,
        region_identifier: u16,
        range_index: u16,
        control_region_index: u16,
        region_length: u64,
        region_offset: u64,
        address: u64,
        interleave_index: u16,
        interleave_ways: u16,
        state: ModuleState,
        _: 2,
    }
}

bits! {
    pub struct ModuleState: u16 {
        has_save_failed: bool = 0,
        has_restore_failed: bool = 1,
        has_flush_failed: bool = 2,
        is_not_armed: bool = 3,
        has_health_events: bool = 4,
        announces_health_events: bool = 5,
        has_mapping_failed: bool = 6,
    }
}

record! {
    pub struct ModuleInterleave<'data> {
        _: 4,
        index: u16,
        _: 2,
        let count: u32 = offsets,
        line_size: u32,
        offsets: List<'data, u32>[count],
    }
}

record! {
    pub struct ModuleManagement<'data> {
        _: 8,
        data: &'data [u8],
    }
}

record! {
    pub struct ControlRegion {
        _: 4,
        index: u16,
        vendor: u16,
        device: u16,
        revision: u16,
        subsystem_vendor: u16,
        subsystem_device: u16,
        subsystem_revision: u16,
        validity: ControlRegionValidity,
        manufacturing_location: u8,
        manufacturing_date: u16,
        _: 2,
        serial_number: u32,
        interface: u16,
        window_count: u16,
        windows: Option<ControlWindows>,
    }
}

bits! {
    pub struct ControlRegionValidity: u8 {
        has_manufacturing: bool = 0,
    }
}

record! {
    pub struct ControlWindows {
        size: u64,
        command_offset: u64,
        command_size: u64,
        status_offset: u64,
        status_size: u64,
        flags: ControlWindowFlags,
        _: 6,
    }
}

bits! {
    pub struct ControlWindowFlags: u16 {
        is_buffered: bool = 0,
    }
}

record! {
    pub struct DataRegion {
        _: 4,
        control_region_index: u16,
        window_count: u16,
        window_offset: u64,
        window_size: u64,
        capacity: u64,
        first_address: u64,
    }
}

record! {
    pub struct FlushHints<'data> {
        _: 4,
        module: ModuleHandle,
        let count: u16 = addresses,
        _: 6,
        addresses: List<'data, u64>[count],
    }
}

record! {
    pub struct PersistenceCapabilities {
        _: 4,
        highest_capability: u8,
        _: 3,
        capabilities: PersistenceFlags,
        _: 4,
    }
}

bits! {
    pub struct PersistenceFlags: u32 {
        flushes_caches_on_power_loss: bool = 0,
        flushes_controllers_on_power_loss: bool = 1,
        has_mirroring: bool = 2,
    }
}
