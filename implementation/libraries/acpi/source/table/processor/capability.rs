// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The hart capabilities table (RHCT), which tells what the harts of a RISC-V platform can do.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::text::Text;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::{Content, Description};

const NODES_POSITION: usize = 56;

record! {
    pub struct HartCapabilities<'data> in Content {
        flags: CapabilityFlags,
        time_base_hertz: u64,
        let count: u32 = nodes,
        let offset: u32 = at nodes,
        nodes: List<'data, CapabilityNode<'data>>[count .. fixed at offset],
    }
}

impl<'data> Description<'data> for HartCapabilities<'data> {
    const SIGNATURE: [u8; 4] = *b"RHCT";
    const REVISION: u8 = 1;
}

impl<'data> HartCapabilities<'data> {
    pub fn resolve(&self, reference: u32) -> Result<CapabilityNode<'data>> {
        self.nodes.resolve(reference, NODES_POSITION)
    }

    pub fn references(&self) -> impl Iterator<Item = Result<u32>> + use<'data> {
        self.nodes.references(NODES_POSITION)
    }
}

bits! {
    pub struct CapabilityFlags: u32 {
        timer_cannot_wake: bool = 0,
    }
}

tagged! {
    pub enum CapabilityNode<'data> in Frame<u16, 0, u16> {
        InstructionSet(InstructionSet<'data>) = 0,
        CacheManagement(CacheManagement) = 1,
        MemoryManagement(MemoryManagement) = 2,
        Hart(HartInformation<'data>) = 0xFFFF,
    }
}

record! {
    pub struct InstructionSet<'data> {
        _: 4,
        revision: u16 = 1,
        let length: u16 = extensions,
        extensions: Text<'data>[length],
        _: align 2,
    }
}

record! {
    pub struct CacheManagement {
        _: 4,
        revision: u16 = 1,
        _: 1,
        management_block_exponent: u8,
        prefetch_block_exponent: u8,
        zero_block_exponent: u8,
    }
}

record! {
    pub struct MemoryManagement {
        _: 4,
        revision: u16 = 1,
        _: 1,
        scheme: AddressScheme,
    }
}

enumeration! {
    pub enum AddressScheme: u8 {
        Bits39 = 0,
        Bits48 = 1,
        Bits57 = 2,
    }
}

record! {
    pub struct HartInformation<'data> {
        _: 4,
        revision: u16 = 1,
        let count: u16 = capabilities,
        processor: u32,
        capabilities: List<'data, u32>[count],
    }
}
