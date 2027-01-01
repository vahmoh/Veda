// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of field list entries in every encoding the specification ever defined.

use acpi::bytecode::attribute::{AccessAttribute, AccessType};
use acpi::bytecode::field::FieldEntry;
use acpi::foundation::error::Error;
use acpi::foundation::name::Segment;
use acpi::foundation::reader::Reader;
use acpi::foundation::writer::Writer;

use crate::{assert_round_trip, path};

#[test]
fn every_entry_has_its_specified_form() {
    let name = Segment::parse("FLD0").unwrap();
    let word = FieldEntry::Access {
        kind: AccessType::Word,
        attribute: AccessAttribute::Normal,
        length: 0,
    };
    let bytes = FieldEntry::Access {
        kind: AccessType::Buffer,
        attribute: AccessAttribute::Bytes,
        length: 16,
    };
    let cases: [(&[u8], FieldEntry<'_>); 7] = [
        (b"FLD0\x08", FieldEntry::Unit { name, bits: 8 }),
        (b"FLD0\x48\x04", FieldEntry::Unit { name, bits: 0x48 }),
        (&[0x00, 0x20], FieldEntry::Gap { bits: 0x20 }),
        (&[0x01, 0x02, 0x00], word),
        (&[0x03, 0x05, 0x0B, 0x10], bytes),
        (b"\x02\\GPIO", FieldEntry::Connection(path("\\GPIO"))),
        (
            &[0x02, 0x11, 0x06, 0x0A, 0x03, 7, 8, 9],
            FieldEntry::Descriptor(&[7, 8, 9]),
        ),
    ];
    for (bytes, entry) in cases {
        assert_eq!(assert_round_trip::<FieldEntry<'_>>(bytes), entry);
    }
}

#[test]
fn packed_protocols_are_understood() {
    let decode = |bytes: [u8; 3]| match Reader::new(&bytes).read().unwrap() {
        FieldEntry::Access {
            kind,
            attribute,
            length,
        } => (kind, attribute, length),
        _ => panic!(),
    };
    assert_eq!(
        decode([1, 0x05, 0x06]),
        (AccessType::Buffer, AccessAttribute::Byte, 0)
    );
    assert_eq!(
        decode([1, 0x45, 9]),
        (AccessType::Buffer, AccessAttribute::Bytes, 9)
    );
    assert_eq!(
        decode([1, 0x85, 9]),
        (AccessType::Buffer, AccessAttribute::RawBytes, 9)
    );
    assert_eq!(
        decode([1, 0xC5, 9]),
        (AccessType::Buffer, AccessAttribute::RawProcessBytes, 9)
    );
}

#[test]
fn oversized_entries_cannot_be_encoded() {
    let write = |entry: FieldEntry<'_>| Writer::measuring().write(&entry).unwrap_err();
    let name = Segment::parse("FLD0").unwrap();
    assert_eq!(
        write(FieldEntry::Unit {
            name,
            bits: 1 << 28
        }),
        Error::ValueOutOfRange
    );
    assert_eq!(
        write(FieldEntry::Gap { bits: u32::MAX }),
        Error::ValueOutOfRange
    );
    let kind = AccessType::Unknown(16);
    let access = FieldEntry::Access {
        kind,
        attribute: AccessAttribute::Normal,
        length: 1,
    };
    assert_eq!(write(access), Error::ValueOutOfRange);
}

#[test]
fn malformed_entries_are_refused() {
    let decode = |bytes: &[u8]| Reader::new(bytes).read::<FieldEntry<'_>>().unwrap_err();
    assert_eq!(decode(&[]), Error::UnexpectedEnd { position: 0 });
    assert_eq!(decode(b"FLD"), Error::UnexpectedEnd { position: 0 });
    assert_eq!(decode(b"9LD0\x08"), Error::InvalidStructure { position: 0 });
    assert_eq!(decode(b"FLD0"), Error::UnexpectedEnd { position: 4 });
    assert_eq!(
        decode(&[0x02, 0x01]),
        Error::InvalidStructure { position: 1 }
    );
    assert_eq!(
        decode(&[0x02, 0x11, 0x03, 0x60, 0]),
        Error::InvalidStructure { position: 1 }
    );
}
