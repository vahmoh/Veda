// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The virtual input-output translation table (VIOT), which describes units of virtual machines.

use crate::foundation::address::PeripheralAddress;
use crate::foundation::error::Result;
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::{Content, Description};

const NODES_POSITION: usize = 48;

record! {
    pub struct VirtualTranslation<'data> in Content {
        let count: u16 = nodes,
        let offset: u16 = at nodes,
        _: 8,
        nodes: List<'data, VirtualTranslationNode<'data>>[count .. fixed at offset],
    }
}

impl<'data> Description<'data> for VirtualTranslation<'data> {
    const SIGNATURE: [u8; 4] = *b"VIOT";
    const REVISION: u8 = 0;
}

impl<'data> VirtualTranslation<'data> {
    pub fn resolve(&self, reference: u16) -> Result<VirtualTranslationNode<'data>> {
        self.nodes.resolve(reference.into(), NODES_POSITION)
    }

    pub fn references(&self) -> impl Iterator<Item = Result<u32>> + use<'data> {
        self.nodes.references(NODES_POSITION)
    }
}

tagged! {
    pub enum VirtualTranslationNode<'data> in Frame<u8, 1, u16> {
        ExpressRange(VirtualExpressRange) = 1,
        MemoryEndpoint(VirtualMemoryEndpoint) = 2,
        ExpressUnit(VirtualExpressUnit) = 3,
        MemoryUnit(VirtualMemoryUnit) = 4,
    }
}

record! {
    pub struct VirtualExpressRange {
        _: 4,
        first_endpoint: u32,
        first_segment: u16,
        last_segment: u16,
        first_address: PeripheralAddress,
        last_address: PeripheralAddress,
        output: u16,
        _: 6,
    }
}

record! {
    pub struct VirtualMemoryEndpoint {
        _: 4,
        endpoint: u32,
        address: u64,
        output: u16,
        _: 6,
    }
}

record! {
    pub struct VirtualExpressUnit {
        _: 4,
        segment: u16,
        location: PeripheralAddress,
        _: 8,
    }
}

record! {
    pub struct VirtualMemoryUnit {
        _: 8,
        address: u64,
    }
}
