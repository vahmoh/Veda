// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The compute express link table (CEDT), which describes host bridges and memory windows.

use crate::foundation::address::PeripheralAddress;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

record! {
    pub struct LinkDiscovery<'data> {
        structures: List<'data, LinkStructure<'data>>,
    }
}

impl<'data> Description<'data> for LinkDiscovery<'data> {
    const SIGNATURE: [u8; 4] = *b"CEDT";
    const REVISION: u8 = 1;
}

tagged! {
    pub enum LinkStructure<'data> in Frame<u8, 1, u16> {
        HostBridge(LinkHostBridge) = 0,
        MemoryWindow(LinkMemoryWindow<'data>) = 1,
        InterleaveArithmetic(LinkInterleaveArithmetic<'data>) = 2,
        PortAssociation(LinkPortAssociation) = 3,
    }
}

record! {
    pub struct LinkHostBridge {
        _: 4,
        identifier: u32,
        version: LinkVersion,
        _: 4,
        address: u64,
        length: u64,
    }
}

enumeration! {
    pub enum LinkVersion: u32 {
        First = 0,
        Second = 1,
    }
}

record! {
    pub struct LinkMemoryWindow<'data> {
        _: 8,
        address: u64,
        length: u64,
        ways: InterleaveWays,
        arithmetic: InterleaveArithmetic,
        _: 2,
        granularity: InterleaveGranularity,
        restrictions: LinkWindowRestrictions,
        throttling_group: u16,
        targets: List<'data, u32>,
    }
}

enumeration! {
    pub enum InterleaveWays: u8 {
        One = 0,
        Two = 1,
        Four = 2,
        Eight = 3,
        Sixteen = 4,
        Three = 8,
        Six = 9,
        Twelve = 10,
    }
}

enumeration! {
    pub enum InterleaveArithmetic: u8 {
        Modulo = 0,
        ExclusiveOr = 1,
    }
}

enumeration! {
    pub enum InterleaveGranularity: u32 {
        Bytes256 = 0,
        Bytes512 = 1,
        Bytes1024 = 2,
        Bytes2048 = 3,
        Bytes4096 = 4,
        Bytes8192 = 5,
        Bytes16384 = 6,
    }
}

bits! {
    pub struct LinkWindowRestrictions: u16 {
        allows_device_coherency: bool = 0,
        allows_host_only_coherency: bool = 1,
        allows_volatile_memory: bool = 2,
        allows_persistent_memory: bool = 3,
        is_fixed: bool = 4,
        allows_back_invalidation: bool = 5,
    }
}

record! {
    pub struct LinkInterleaveArithmetic<'data> {
        _: 6,
        granularity: u8,
        let count: u8 = maps,
        maps: List<'data, u64>[count],
    }
}

record! {
    pub struct LinkPortAssociation {
        _: 4,
        segment: u16,
        address: PeripheralAddress,
        protocol: LinkProtocol,
        register_address: u64,
    }
}

enumeration! {
    pub enum LinkProtocol: u8 {
        InputOutput = 0,
        CacheMemory = 1,
    }
}
