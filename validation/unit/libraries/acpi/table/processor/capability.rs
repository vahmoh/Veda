// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the hart capabilities: extension texts, cache blocks, address schemes and their users.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::text::Text;
use acpi::table::processor::capability::{
    AddressScheme, CacheManagement, CapabilityFlags, CapabilityNode, HartCapabilities,
    HartInformation, InstructionSet, MemoryManagement,
};
use acpi::table::system::header::Table;

use crate::{assert_table, codes, encode, seal, wire};

fn check(test: impl FnOnce(&HartCapabilities<'_>, &[u8])) {
    let used = [56, 72];
    let nodes = [
        CapabilityNode::InstructionSet(InstructionSet {
            extensions: Text::from("rv64imaf"),
            ..InstructionSet::default()
        }),
        CapabilityNode::CacheManagement(CacheManagement {
            management_block_exponent: 6,
            prefetch_block_exponent: 5,
            zero_block_exponent: 4,
            ..CacheManagement::default()
        }),
        CapabilityNode::MemoryManagement(MemoryManagement {
            scheme: AddressScheme::Bits57,
            ..MemoryManagement::default()
        }),
        CapabilityNode::Hart(HartInformation {
            processor: 3,
            capabilities: List::new(&used),
            ..HartInformation::default()
        }),
    ];
    let expected = HartCapabilities {
        flags: CapabilityFlags {
            timer_cannot_wake: true,
        },
        time_base_hertz: 10_000_000,
        nodes: List::new(&nodes),
    };
    let content = wire![
        1_u32,
        10_000_000_u64,
        4_u32,
        56_u32,
        [0_u16.to_le_bytes(), 18_u16.to_le_bytes()].concat(),
        1_u16,
        9_u16,
        b"rv64imaf\0",
        0_u8,
        1_u16,
        10_u16,
        1_u16,
        [0_u8, 6, 5, 4],
        2_u16,
        8_u16,
        1_u16,
        [0_u8, 2],
        0xFFFF_u16,
        20_u16,
        1_u16,
        2_u16,
        3_u32,
        56_u32,
        72_u32,
    ];
    test(&expected, &seal(*b"RHCT", 1, &content));
}

#[test]
fn every_node_survives_the_trip() {
    check(|expected, bytes| assert_table(expected, bytes));
}

#[test]
fn texts_are_padded_to_even_lengths() {
    for (extensions, length) in [("rv32i", 14), ("rv64im", 16)] {
        let node = CapabilityNode::InstructionSet(InstructionSet {
            extensions: Text::from(extensions),
            ..InstructionSet::default()
        });
        assert_eq!(encode(&node).len(), length);
    }
}

#[test]
fn harts_refer_to_their_capabilities() {
    check(|expected, bytes| {
        let table = Table::<HartCapabilities<'_>>::parse(bytes).unwrap();
        for capabilities in [*expected, table.content] {
            let references = [56, 74, 84, 92];
            assert!(capabilities.references().eq(references.map(Ok)));
            for (node, reference) in capabilities.nodes.iter().zip(references) {
                assert_eq!(capabilities.resolve(reference), node);
            }
            let outcome = capabilities.resolve(112);
            assert_eq!(outcome, Err(Error::IndexOutOfBounds));
        }
    });
}

#[test]
fn a_table_without_nodes_is_a_table() {
    let content = [0; 20];
    assert_table(&HartCapabilities::default(), &seal(*b"RHCT", 1, &content));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        AddressScheme: u8 {
            Bits39 = 0,
            Bits48 = 1,
            Bits57 = 2,
        }
    }
}
