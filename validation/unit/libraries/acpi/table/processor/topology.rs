// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the processor topology: the nodes, and the references between them.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::text::FixedText;
use acpi::table::processor::topology::{
    CacheAllocation, CacheAttributes, CacheKind, CacheNode, CacheValidity, IdentificationNode,
    ProcessorFlags, ProcessorNode, ProcessorTopology, TopologyNode,
};
use acpi::table::system::header::Table;

use crate::{assert_table, codes, positions, seal, wire};

const CACHE: CacheNode = CacheNode {
    validity: CacheValidity {
        has_size: true,
        has_set_count: true,
        has_associativity: true,
        has_allocation: true,
        has_kind: true,
        has_write_policy: true,
        has_line_size: true,
        has_identifier: true,
    },
    next_level: 0,
    size: 0x8000,
    set_count: 64,
    associativity: 8,
    attributes: CacheAttributes {
        allocation: CacheAllocation::ReadWrite,
        kind: CacheKind::Unified,
        is_write_through: true,
    },
    line_size: 64,
    identifier: Some(5),
};

fn check(test: impl FnOnce(&ProcessorTopology<'_>, &[u8])) {
    let resources = [36, 64];
    let nodes = [
        TopologyNode::Cache(CACHE),
        TopologyNode::Identification(IdentificationNode {
            vendor: FixedText::new(*b"ARMH"),
            first_level: 1,
            second_level: 2,
            major_revision: 3,
            minor_revision: 4,
            spin_revision: 5,
        }),
        TopologyNode::Processor(ProcessorNode {
            flags: ProcessorFlags {
                is_package: true,
                is_uniform: true,
                ..ProcessorFlags::default()
            },
            parent: 0,
            processor: 7,
            resources: List::new(&resources),
        }),
        TopologyNode::Processor(ProcessorNode {
            flags: ProcessorFlags {
                has_processor: true,
                is_thread: true,
                is_leaf: true,
                ..ProcessorFlags::default()
            },
            parent: 94,
            processor: 1,
            resources: List::default(),
        }),
    ];
    let content = wire![
        [1_u8, 28, 0, 0],
        0xFF_u32,
        0_u32,
        0x8000_u32,
        64_u32,
        [8_u8, 0x1A],
        64_u16,
        5_u32,
        [2_u8, 30, 0, 0],
        b"ARMH",
        1_u64,
        2_u64,
        3_u16,
        4_u16,
        5_u16,
        [0_u8, 28, 0, 0],
        0x11_u32,
        0_u32,
        7_u32,
        2_u32,
        36_u32,
        64_u32,
        [0_u8, 20, 0, 0],
        0xE_u32,
        94_u32,
        1_u32,
        0_u32,
    ];
    let expected = ProcessorTopology {
        nodes: List::new(&nodes),
    };
    test(&expected, &seal(*b"PPTT", 3, &content));
}

#[test]
fn every_node_survives_the_trip() {
    check(|expected, bytes| assert_table(expected, bytes));
}

#[test]
fn references_name_the_same_nodes_in_both_forms() {
    check(|expected, bytes| {
        let table = Table::<ProcessorTopology<'_>>::parse(bytes).unwrap();
        for topology in [*expected, table.content] {
            let references = [36, 64, 94, 122];
            assert!(topology.references().eq(references.map(Ok)));
            for (node, reference) in topology.nodes.iter().zip(references) {
                assert_eq!(topology.resolve(reference), node);
            }
            for outside in [0, 35, 142, u32::MAX] {
                assert_eq!(topology.resolve(outside), Err(Error::IndexOutOfBounds));
            }
        }
        assert_eq!(expected.resolve(37), Err(Error::IndexOutOfBounds));
        assert!(table.content.resolve(37).is_err());
    });
}

#[test]
fn references_count_what_newer_revisions_add_to_a_node() {
    let content = wire![
        [0_u8, 24, 0, 0],
        [0_u8; 16],
        0xAAAA_AAAA_u32,
        [0_u8, 8, 0, 0],
        0_u32,
        [0_u8, 20, 0, 0],
        0_u32,
        36_u32,
        [0_u8; 8],
    ];
    let bytes = seal(*b"PPTT", 3, &content);
    let table = Table::<ProcessorTopology<'_>>::parse(&bytes).unwrap();
    let topology = table.content;
    let references: Vec<_> = topology.references().collect();
    let refusal = Err(Error::UnexpectedEnd { position: 68 });
    assert_eq!(references, [Ok(36), refusal, Ok(68)]);
    let last = topology.nodes.iter().nth(2).unwrap();
    assert_eq!(topology.resolve(68), last);
    assert!(last.is_ok());
}

#[test]
fn nothing_can_refer_beyond_a_node_that_fits_nowhere() {
    let resources = [36; 60];
    let small = TopologyNode::Processor(ProcessorNode::default());
    let endless = TopologyNode::Processor(ProcessorNode {
        resources: List::new(&resources),
        ..ProcessorNode::default()
    });
    let nodes = [small, endless, small];
    let topology = ProcessorTopology {
        nodes: List::new(&nodes),
    };
    let references: Vec<_> = topology.references().collect();
    assert_eq!(references, [Ok(36), Ok(56), Err(Error::ValueOutOfRange)]);
    assert_eq!(topology.resolve(56), Ok(endless));
}

#[test]
fn old_caches_have_no_identifier() {
    let nodes = [TopologyNode::Cache(CacheNode {
        identifier: None,
        ..CacheNode::default()
    })];
    let expected = ProcessorTopology {
        nodes: List::new(&nodes),
    };
    let content = wire![[1_u8, 24, 0, 0], [0_u8; 20]];
    assert_table(&expected, &seal(*b"PPTT", 3, &content));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        CacheAllocation: u8 {
            Read = 0,
            Write = 1,
            ReadWrite = 2,
            ReadWriteAlternate = 3,
        }
        CacheKind: u8 {
            Data = 0,
            Instruction = 1,
            Unified = 2,
            UnifiedAlternate = 3,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        CacheAttributes {
            allocation = 0..=1,
            kind = 2..=3,
            is_write_through = 4,
        }
    }
}
