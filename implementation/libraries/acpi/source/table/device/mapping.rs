// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The input-output mapping table (RIMT), a graph of devices and translation units on RISC-V.

use crate::foundation::address::PeripheralAddress;
use crate::foundation::bits::bits;
use crate::foundation::error::Result;
use crate::foundation::list::List;
use crate::foundation::record::{Body, record};
use crate::foundation::text::Text;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::{Content, Description};

const NODES_POSITION: usize = 48;

record! {
    pub struct MappingTopology<'data> in Content {
        let count: u32 = nodes,
        let offset: u32 = at nodes,
        _: 4,
        nodes: List<'data, MappingNode<'data>>[count .. fixed at offset],
    }
}

impl<'data> Description<'data> for MappingTopology<'data> {
    const SIGNATURE: [u8; 4] = *b"RIMT";
    const REVISION: u8 = 1;
}

impl<'data> MappingTopology<'data> {
    pub fn resolve(&self, reference: u32) -> Result<MappingNode<'data>> {
        self.nodes.resolve(reference, NODES_POSITION)
    }

    pub fn references(&self) -> impl Iterator<Item = Result<u32>> + use<'data> {
        self.nodes.references(NODES_POSITION)
    }
}

tagged! {
    pub enum MappingNode<'data> in Frame<u8, 1, u16> {
        Unit(MappingUnit<'data>) = 0,
        RootComplex(MappingRootComplex<'data>) = 1,
        PlatformDevice(MappingPlatformDevice<'data>) = 2,
    }
}

record! {
    pub struct MappingUnit<'data> in Body {
        _: 1,
        revision: u8 = 1,
        _: 4,
        identifier: u16,
        hardware_identifier: [u8; 8],
        address: u64,
        flags: MappingUnitFlags,
        domain: u32,
        segment: u16,
        location: PeripheralAddress,
        let count: u16 = wires,
        let offset: u16 = at wires,
        wires: List<'data, MappingWire>[count at offset],
    }
}

bits! {
    pub struct MappingUnitFlags: u32 {
        is_express_device: bool = 0,
        has_domain: bool = 1,
    }
}

record! {
    pub struct MappingWire {
        interrupt: u32,
        flags: MappingWireFlags,
    }
}

bits! {
    pub struct MappingWireFlags: u32 {
        is_level_triggered: bool = 0,
        is_active_high: bool = 1,
    }
}

record! {
    pub struct MappingRootComplex<'data> in Body {
        _: 1,
        revision: u8 = 1,
        _: 4,
        identifier: u16,
        flags: MappingRootComplexFlags,
        _: 2,
        segment: u16,
        let offset: u16 = at mappings,
        let count: u16 = mappings,
        mappings: List<'data, SourceMapping>[count at offset],
    }
}

bits! {
    pub struct MappingRootComplexFlags: u32 {
        has_translation_services: bool = 0,
        has_page_requests: bool = 1,
    }
}

record! {
    pub struct MappingPlatformDevice<'data> in Body {
        _: 1,
        revision: u8 = 1,
        _: 4,
        identifier: u16,
        let offset: u16 = at mappings,
        let count: u16 = mappings,
        path: Text<'data>,
        _: align 4,
        mappings: List<'data, SourceMapping>[count at offset],
    }
}

record! {
    pub struct SourceMapping {
        first_source: u32,
        count: u32,
        first_destination: u32,
        destination: u32,
        flags: SourceMappingFlags,
    }
}

bits! {
    pub struct SourceMappingFlags: u32 {
        needs_translation_services: bool = 0,
        needs_page_requests: bool = 1,
    }
}
