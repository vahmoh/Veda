// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The processor properties topology table (PPTT), a tree of processors and the caches they share.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::text::FixedText;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::{Description, HEADER_LENGTH};

record! {
    pub struct ProcessorTopology<'data> {
        nodes: List<'data, TopologyNode<'data>>,
    }
}

impl<'data> Description<'data> for ProcessorTopology<'data> {
    const SIGNATURE: [u8; 4] = *b"PPTT";
    const REVISION: u8 = 3;
}

impl<'data> ProcessorTopology<'data> {
    pub fn resolve(&self, reference: u32) -> Result<TopologyNode<'data>> {
        self.nodes.resolve(reference, HEADER_LENGTH)
    }

    pub fn references(&self) -> impl Iterator<Item = Result<u32>> + use<'data> {
        self.nodes.references(HEADER_LENGTH)
    }
}

tagged! {
    pub enum TopologyNode<'data> in Frame<u8, 0, u8> {
        Processor(ProcessorNode<'data>) = 0,
        Cache(CacheNode) = 1,
        Identification(IdentificationNode) = 2,
    }
}

record! {
    pub struct ProcessorNode<'data> {
        _: 4,
        flags: ProcessorFlags,
        parent: u32,
        processor: u32,
        let count: u32 = resources,
        resources: List<'data, u32>[count],
    }
}

bits! {
    pub struct ProcessorFlags: u32 {
        is_package: bool = 0,
        has_processor: bool = 1,
        is_thread: bool = 2,
        is_leaf: bool = 3,
        is_uniform: bool = 4,
    }
}

record! {
    pub struct CacheNode {
        _: 4,
        validity: CacheValidity,
        next_level: u32,
        size: u32,
        set_count: u32,
        associativity: u8,
        attributes: CacheAttributes,
        line_size: u16,
        identifier: Option<u32>,
    }
}

bits! {
    pub struct CacheValidity: u32 {
        has_size: bool = 0,
        has_set_count: bool = 1,
        has_associativity: bool = 2,
        has_allocation: bool = 3,
        has_kind: bool = 4,
        has_write_policy: bool = 5,
        has_line_size: bool = 6,
        has_identifier: bool = 7,
    }
}

bits! {
    pub struct CacheAttributes: u8 {
        allocation: CacheAllocation = 0..=1,
        kind: CacheKind = 2..=3,
        is_write_through: bool = 4,
    }
}

enumeration! {
    pub enum CacheAllocation: u8 {
        Read = 0,
        Write = 1,
        ReadWrite = 2,
        ReadWriteAlternate = 3,
    }
}

enumeration! {
    pub enum CacheKind: u8 {
        Data = 0,
        Instruction = 1,
        Unified = 2,
        UnifiedAlternate = 3,
    }
}

record! {
    pub struct IdentificationNode {
        _: 4,
        vendor: FixedText<4>,
        first_level: u64,
        second_level: u64,
        major_revision: u16,
        minor_revision: u16,
        spin_revision: u16,
    }
}
