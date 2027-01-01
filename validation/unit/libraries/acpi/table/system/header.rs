// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the common table header: signatures, lengths, checksums and their failures.

use acpi::foundation::checksum;
use acpi::foundation::error::Error;
use acpi::foundation::reader::Reader;
use acpi::table::diagnosis::record::BootErrorRecord;
use acpi::table::memory::module::{MemoryTopology, NestedMemoryTopology};
use acpi::table::system::header::{Header, Identity, Table};

use crate::{assert_encoding, encode, refuse, seal, wire};

fn table() -> Vec<u8> {
    seal(*b"BERT", 1, &wire![0x1000_u32, 0x2000_u64])
}

#[test]
fn a_header_reads_field_by_field() {
    let bytes = table();
    let header: Header = Reader::new(&bytes).read().unwrap();
    assert_eq!(format!("{}", header.signature), "BERT");
    assert_eq!((header.length, header.revision), (48, 1));
    assert_eq!(format!("{:?}", header.identity.product), "\"HARNESS\"");
    assert_encoding(&header, &bytes[..36]);
}

#[test]
fn a_written_table_sums_to_zero() {
    for revision in 0..=255 {
        let table = Table {
            revision,
            identity: Identity::default(),
            content: BootErrorRecord {
                length: 7,
                address: 9,
            },
        };
        let bytes = encode(&table);
        assert_eq!(checksum::sum(&bytes), 0);
        assert_eq!(Table::parse(&bytes), Ok(table));
    }
}

#[test]
fn every_damaged_byte_is_noticed() {
    let sound = table();
    for position in 0..sound.len() {
        let mut bytes = sound.clone();
        bytes[position] ^= 0x10;
        assert!(
            Table::<BootErrorRecord>::parse(&bytes).is_err(),
            "{position}"
        );
    }
}

#[test]
fn damage_can_be_ignored_on_request() {
    let mut bytes = table();
    bytes[9] ^= 0xFF;
    assert_eq!(
        Table::<BootErrorRecord>::parse(&bytes),
        Err(Error::ChecksumMismatch)
    );
    let table = Table::<BootErrorRecord>::parse_unverified(&bytes).unwrap();
    assert_eq!(table.content.address, 0x2000);
    bytes[0] = b'X';
    assert_eq!(
        Table::<BootErrorRecord>::parse_unverified(&bytes),
        Err(Error::SignatureMismatch)
    );
}

#[test]
fn lengths_are_never_believed_blindly() {
    for (length, expected) in [
        (0_u32, Error::InvalidStructure { position: 0 }),
        (35, Error::InvalidStructure { position: 0 }),
        (36, Error::UnexpectedEnd { position: 36 }),
        (49, Error::UnexpectedEnd { position: 0 }),
        (u32::MAX, Error::UnexpectedEnd { position: 0 }),
    ] {
        let mut bytes = table();
        bytes[4..8].copy_from_slice(&length.to_le_bytes());
        assert_eq!(Table::<BootErrorRecord>::parse(&bytes), Err(expected));
    }
}

#[test]
fn a_revision_chooses_its_content() {
    for revision in 0..=u8::MAX {
        let is_nested = revision < 2;
        let bytes = seal(*b"PMTT", revision, &[0; 4]);
        let header: Header = Reader::new(&bytes).read().unwrap();
        assert_eq!(header.introduces::<NestedMemoryTopology<'_>>(), is_nested);
        assert_eq!(header.introduces::<MemoryTopology<'_>>(), !is_nested);
        assert!(!header.introduces::<BootErrorRecord>());
        let nested = Table {
            revision,
            ..Table::new(header.identity, NestedMemoryTopology::default())
        };
        let listed = Table {
            revision,
            ..Table::new(header.identity, MemoryTopology::default())
        };
        let unsupported = Error::Unsupported;
        if is_nested {
            assert_eq!(encode(&nested), bytes);
            assert_eq!(Table::parse(&bytes), Ok(nested));
            assert_eq!(refuse(&listed), Error::ValueOutOfRange);
            let outcome = Table::<MemoryTopology<'_>>::parse_unverified(&bytes);
            assert_eq!(outcome, Err(unsupported));
        } else {
            assert_eq!(encode(&listed), bytes);
            assert_eq!(Table::parse(&bytes), Ok(listed));
            assert_eq!(refuse(&nested), Error::ValueOutOfRange);
            let outcome = Table::<NestedMemoryTopology<'_>>::parse_unverified(&bytes);
            assert_eq!(outcome, Err(unsupported));
        }
    }
}

#[test]
fn bytes_after_the_table_are_left_alone() {
    let bytes = wire![table(), b"rest"];
    let mut reader = Reader::new(&bytes);
    let table: Table<BootErrorRecord> = reader.read().unwrap();
    assert_eq!(table.content.length, 0x1000);
    assert_eq!(reader.remaining(), b"rest");
}
