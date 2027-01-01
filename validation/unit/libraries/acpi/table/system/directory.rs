// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the root tables and of the discovery of every other table, damaged memory included.

use std::collections::BTreeMap;

use acpi::foundation::checksum::verify;
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::text::FixedText;
use acpi::table::diagnosis::record::BootErrorRecord;
use acpi::table::diagnosis::watchdog::WatchdogActions;
use acpi::table::firmware::internet::InternetBoot;
use acpi::table::system::directory::{Directory, ExtendedRootTable, PhysicalMemory, RootTable};
use acpi::table::system::fixed::{ExtendedBlocks, FixedDescription};
use acpi::table::system::header::{Identity, Table};
use acpi::table::system::pointer::RootPointer;

use crate::{assert_table, encode, seal, wire};

#[derive(Default)]
struct Memory(BTreeMap<u64, Vec<u8>>);

impl Memory {
    fn place(&mut self, address: u64, bytes: Vec<u8>) {
        self.0.insert(address, bytes);
    }
}

impl<'data> PhysicalMemory<'data> for &'data Memory {
    fn view(&self, address: u64, length: usize) -> Option<&'data [u8]> {
        self.0.get(&address)?.get(..length)
    }
}

fn error_record(address: u64) -> Vec<u8> {
    seal(*b"BERT", 1, &wire![1_u32, address])
}

fn platform() -> Memory {
    let mut memory = Memory::default();
    let pointer = RootPointer {
        manufacturer: FixedText::default(),
        revision: 2,
        root_table: 0x100,
        extended_root_table: Some(0x200),
    };
    let description = FixedDescription {
        definition_block: 0xBAD,
        extended: Some(ExtendedBlocks {
            definition_block: 0x500,
            ..ExtendedBlocks::default()
        }),
        reset_register: Some(acpi::foundation::address::GenericAddress::ABSENT),
        reset_value: Some(0),
        arm_boot: Some(acpi::table::system::fixed::ArmBootFeatures::default()),
        minor_revision: Some(0),
        ..FixedDescription::default()
    };
    memory.place(0x10, encode(&pointer));
    memory.place(0x100, seal(*b"RSDT", 1, &wire![0x700_u32]));
    let addresses = wire![
        0x300_u64, 0_u64, 0x400_u64, 0xDEAD_u64, 0x600_u64, 0x800_u64, 0x700_u64
    ];
    memory.place(0x200, seal(*b"XSDT", 1, &addresses));
    memory.place(0x300, encode(&Table::new(Identity::default(), description)));
    memory.place(0x400, error_record(1));
    memory.place(0x500, seal(*b"DSDT", 2, b"code"));
    memory.place(0x600, seal(*b"SSDT", 2, b"more"));
    memory.place(0x700, error_record(2));
    memory.place(0x800, seal(*b"PSDT", 1, b"old"));
    memory
}

fn signatures(directory: &Directory<'_, &Memory>) -> Vec<String> {
    let entries = directory.entries();
    entries
        .map(|entry| {
            entry.map_or_else(
                |error| format!("{error:?}"),
                |entry| entry.header.signature.to_string(),
            )
        })
        .collect()
}

#[test]
fn root_tables_hold_addresses() {
    let addresses = [1_u32, 2];
    let expected = RootTable {
        addresses: List::new(&addresses),
    };
    assert_table(&expected, &seal(*b"RSDT", 1, &wire![1_u32, 2_u32]));
    let addresses = [1_u64 << 40, 2];
    let expected = ExtendedRootTable {
        addresses: List::new(&addresses),
    };
    assert_table(&expected, &seal(*b"XSDT", 1, &wire![1_u64 << 40, 2_u64]));
}

#[test]
fn the_extended_root_leads_to_every_table() {
    let memory = platform();
    let directory = Directory::open(&memory, 0x10).unwrap();
    assert_eq!(
        signatures(&directory),
        ["FACP", "BERT", "Unsupported", "SSDT", "PSDT", "BERT"]
    );
    let table: Table<BootErrorRecord> = directory.table().unwrap();
    assert_eq!(table.content.address, 1);
    let tables = directory.tables::<BootErrorRecord>();
    let addresses: Vec<_> = tables.map(|table| table.unwrap().content.address).collect();
    assert_eq!(addresses, [1, 2]);
    assert_eq!(
        directory.table::<WatchdogActions<'_>>(),
        Err(Error::UndefinedName)
    );
    let blocks: Vec<_> = directory
        .definition_blocks()
        .map(|block| block.unwrap().bytes[36..].to_vec())
        .collect();
    assert_eq!(blocks, [&b"code"[..], b"more", b"old"]);
}

#[test]
fn tables_are_found_by_all_of_their_signatures() {
    let mut memory = platform();
    let content = wire![[0_u8; 12], [1_u8, 1, 18, 0], [0_u8; 14]];
    memory.place(0x400, seal(*b"BIFT", 1, &content));
    let directory = Directory::open(&memory, 0x10).unwrap();
    assert_eq!(signatures(&directory)[1], "BIFT");
    let table: Table<InternetBoot<'_>> = directory.table().unwrap();
    assert_eq!(table.content.connections.iter().count(), 2);
    assert_eq!(directory.tables::<InternetBoot<'_>>().count(), 1);
}

#[test]
fn a_table_may_consist_of_its_header() {
    let mut memory = platform();
    memory.place(0x600, seal(*b"SSDT", 2, &[]));
    let directory = Directory::open(&memory, 0x10).unwrap();
    assert_eq!(signatures(&directory)[3], "SSDT");
}

#[test]
fn the_old_root_steps_in_when_the_new_one_fails() {
    for damage in [0, 9, 42] {
        let mut memory = platform();
        memory.0.get_mut(&0x200).unwrap()[damage] ^= 1;
        let directory = Directory::open(&memory, 0x10).unwrap();
        assert_eq!(directory.root().address, 0x100, "{damage}");
        assert_eq!(signatures(&directory), ["BERT"], "{damage}");
        let mut blocks = directory.definition_blocks();
        assert_eq!(blocks.next(), Some(Err(Error::UndefinedName)));
        assert_eq!(blocks.next(), None);
    }
}

#[test]
fn a_damaged_root_is_better_than_none() {
    let open = |memory: &Memory, root_table: u32, extended_root_table: Option<u64>| {
        let pointer = RootPointer {
            root_table,
            revision: 2,
            extended_root_table,
            ..RootPointer::default()
        };
        Directory::from_pointer(memory, &pointer).map(|directory| directory.root().address)
    };
    let mut memory = platform();
    memory.0.get_mut(&0x200).unwrap()[9] ^= 1;
    memory.place(0x900, seal(*b"RSDT", 1, &[]));
    for legacy in [0, 0x300, 0xDEAD, 0x900] {
        assert_eq!(open(&memory, legacy, Some(0x200)), Ok(0x200), "{legacy}");
    }
    assert_eq!(open(&memory, 0x100, Some(0x200)), Ok(0x100));
    memory.0.get_mut(&0x100).unwrap()[9] ^= 1;
    assert_eq!(open(&memory, 0x100, Some(0x200)), Ok(0x200));
    assert_eq!(open(&memory, 0x100, None), Ok(0x100));
    assert_eq!(open(&memory, 0x100, Some(0)), Ok(0x100));
    let directory = Directory::open(&memory, 0x10).unwrap();
    assert_eq!(signatures(&directory).len(), 6);
    let root = directory.root();
    assert_eq!(root.header.signature.to_string(), "XSDT");
    assert_eq!(verify(root.bytes), Err(Error::ChecksumMismatch));
    for (legacy, extended, error) in [
        (0xDEAD, None, Error::Unsupported),
        (0x200, None, Error::SignatureMismatch),
        (0, None, Error::UndefinedName),
        (0, Some(0), Error::UndefinedName),
        (0, Some(0x100), Error::SignatureMismatch),
        (0xDEAD, Some(0x100), Error::SignatureMismatch),
    ] {
        assert_eq!(open(&memory, legacy, extended), Err(error));
    }
}

#[test]
fn a_perfect_root_leaves_the_old_one_alone() {
    let memory = platform();
    let view = |address, length| {
        assert_ne!(address, 0x100, "the old root was touched");
        assert_ne!(address, 0, "nothing lives there");
        (&memory).view(address, length)
    };
    let directory = Directory::open(view, 0x10).unwrap();
    assert_eq!(directory.root().address, 0x200);
    assert_eq!(directory.entries().count(), 6);
}

#[test]
fn damaged_descriptions_still_lead_to_the_code() {
    let mut memory = platform();
    memory.0.get_mut(&0x300).unwrap()[9] ^= 1;
    memory.0.get_mut(&0x500).unwrap()[9] ^= 1;
    let directory = Directory::open(&memory, 0x10).unwrap();
    let description = directory.table::<FixedDescription>();
    assert_eq!(description, Err(Error::ChecksumMismatch));
    let addresses = directory.definition_blocks().map(|block| {
        let block = block.unwrap();
        block.address
    });
    assert_eq!(addresses.collect::<Vec<_>>(), [0x500, 0x600, 0x800]);
    let empty = encode(&Table::new(
        Identity::default(),
        FixedDescription::default(),
    ));
    memory.place(0x300, empty);
    let directory = Directory::open(&memory, 0x10).unwrap();
    let first = directory.definition_blocks().next().unwrap();
    assert_eq!(first, Err(Error::UndefinedName));
}

#[test]
fn a_root_that_lists_nothing_is_passed_over() {
    let open = |memory: &Memory, root_table: u32| {
        let pointer = RootPointer {
            root_table,
            revision: 2,
            extended_root_table: Some(0x200),
            ..RootPointer::default()
        };
        Directory::from_pointer(memory, &pointer).map(|directory| signatures(&directory))
    };
    let mut memory = platform();
    for addresses in [Vec::new(), wire![0_u64], wire![0_u64, 0_u64, 0_u64]] {
        memory.place(0x200, seal(*b"XSDT", 1, &addresses));
        assert_eq!(open(&memory, 0x100), Ok(vec!["BERT".to_owned()]));
        assert_eq!(open(&memory, 0), Ok(vec![]));
        assert_eq!(open(&memory, 0xDEAD), Ok(vec![]));
        assert_eq!(open(&memory, 0x300), Ok(vec![]));
    }
    let addresses = wire![0_u64, 0xDEAD_u64];
    memory.place(0x200, seal(*b"XSDT", 1, &addresses));
    assert_eq!(open(&memory, 0x100), Ok(vec!["Unsupported".to_owned()]));
}

#[test]
fn an_old_pointer_uses_the_old_root() {
    let mut memory = platform();
    let pointer = RootPointer {
        root_table: 0x100,
        ..RootPointer::default()
    };
    memory.place(0x10, encode(&pointer));
    let directory = Directory::open(&memory, 0x10).unwrap();
    assert_eq!(signatures(&directory), ["BERT"]);
}

#[test]
fn a_longer_pointer_is_seen_whole() {
    let mut memory = platform();
    let mut bytes = memory.0[&0x10].clone();
    bytes.resize(300, 1);
    bytes[20] = 64;
    bytes[32] = 0;
    let sum = bytes[..64].iter().copied().fold(0, u8::wrapping_add);
    bytes[32] = sum.wrapping_neg();
    memory.place(0x10, bytes);
    let directory = Directory::open(&memory, 0x10).unwrap();
    assert_eq!(signatures(&directory).len(), 6);
}

#[test]
fn memory_that_cannot_be_seen_is_an_error() {
    let memory = Memory::default();
    let outcome = Directory::open(&memory, 0x10).map(|directory| signatures(&directory));
    assert_eq!(outcome, Err(Error::Unsupported));
    let closure = |_: u64, _: usize| None;
    assert!(Directory::open(closure, 0x10).is_err());
}

#[test]
fn a_wrong_first_block_is_not_executed() {
    let mut memory = platform();
    memory.place(0x500, seal(*b"SSDT", 2, b"code"));
    let directory = Directory::open(&memory, 0x10).unwrap();
    let first = directory.definition_blocks().next().unwrap();
    assert_eq!(first, Err(Error::SignatureMismatch));
}
