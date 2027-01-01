// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the error status block and its sections.

use acpi::foundation::decimal::CodedDecimal;
use acpi::foundation::error::Error;
use acpi::foundation::identifier::UniversallyUniqueIdentifier;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::foundation::text::FixedText;
use acpi::table::diagnosis::status::{
    ErrorSection, ErrorSeverity, ErrorStatus, ErrorTime, ErrorTimeFlags, SectionFlags,
};

use crate::{assert_encoding, encode, positions, refuse, wire};

const KIND: UniversallyUniqueIdentifier = UniversallyUniqueIdentifier::from_bytes([7; 16]);
const UNIT: UniversallyUniqueIdentifier = UniversallyUniqueIdentifier::from_bytes([8; 16]);

fn sections() -> [ErrorSection<'static>; 2] {
    [
        ErrorSection {
            kind: KIND,
            severity: ErrorSeverity::Fatal,
            revision: 0x0201,
            flags: SectionFlags {
                is_primary: true,
                has_overflowed: true,
                ..SectionFlags::default()
            },
            unit: Some(UNIT),
            unit_text: Some(FixedText::new(*b"SLOT 1              ")),
            time: None,
            data: b"first",
        },
        ErrorSection {
            kind: KIND,
            severity: ErrorSeverity::Informational,
            revision: 0x0300,
            time: Some(ErrorTime {
                second: CodedDecimal::from_bits(0x01),
                minute: CodedDecimal::from_bits(0x02),
                hour: CodedDecimal::from_bits(0x03),
                flags: ErrorTimeFlags { is_precise: true },
                day: CodedDecimal::from_bits(0x31),
                month: CodedDecimal::from_bits(0x12),
                year: CodedDecimal::from_bits(0x26),
                century: CodedDecimal::from_bits(0x20),
            }),
            data: b"second!",
            ..ErrorSection::default()
        },
    ]
}

fn encoded_sections() -> Vec<u8> {
    wire![
        [7_u8; 16],
        1_u32,
        0x0201_u16,
        [0b011_u8, 0x81],
        5_u32,
        [8_u8; 16],
        b"SLOT 1              ",
        b"first",
        [7_u8; 16],
        3_u32,
        0x0300_u16,
        [0b100_u8, 0],
        7_u32,
        [0_u8; 16],
        [0_u8; 20],
        [1_u8, 2, 3, 1, 0x31, 0x12, 0x26, 0x20],
        b"second!",
    ]
}

#[test]
fn a_status_block_counts_and_measures_its_sections() {
    let sections = sections();
    let encoded = encoded_sections();
    let length = u32::try_from(encoded.len()).unwrap();
    let status = ErrorStatus {
        has_uncorrectable: true,
        has_several_correctable: true,
        severity: ErrorSeverity::Fatal,
        sections: List::new(&sections),
        raw_data: b"raw",
        ..ErrorStatus::default()
    };
    let bytes = wire![
        0b10_1001_u32,
        length + 20,
        3_u32,
        length,
        1_u32,
        encoded,
        b"raw"
    ];
    assert_encoding(&status, &bytes);
    let quiet = ErrorStatus {
        raw_data: b"",
        ..status
    };
    let bytes = wire![
        0b10_1001_u32,
        0_u32,
        0_u32,
        length,
        1_u32,
        encoded_sections()
    ];
    assert_encoding(&quiet, &bytes);
}

#[test]
fn a_status_block_has_room_for_a_thousand_sections() {
    let crowd = vec![ErrorSection::default(); 1024];
    let status = |count| ErrorStatus {
        has_correctable: true,
        has_several_uncorrectable: true,
        sections: List::new(&crowd[..count]),
        ..ErrorStatus::default()
    };
    let bytes = encode(&status(1023));
    assert_eq!(bytes[..4], 0x3FF6_u32.to_le_bytes());
    assert_eq!(Reader::new(&bytes).read(), Ok(status(1023)));
    assert_eq!(refuse(&status(1024)), Error::ValueOutOfRange);
}

#[test]
fn raw_data_may_lie_anywhere_inside_the_block() {
    let bytes = wire![
        0_u32, 30_u32, 2_u32, 0_u32, 3_u32, [0_u8; 10], b"rw", b"next"
    ];
    let mut reader = Reader::new(&bytes);
    let status: ErrorStatus<'_> = reader.read().unwrap();
    assert_eq!(status.raw_data, b"rw");
    assert_eq!(reader.remaining(), b"next");
    let bytes = wire![0_u32, 4_u32, 2_u32, 0_u32, 3_u32];
    let mut reader = Reader::new(&bytes);
    assert_eq!(reader.read::<ErrorStatus<'_>>().unwrap().raw_data, [4, 0]);
    assert!(reader.is_empty());
    let bytes = wire![0_u32, u32::MAX, 1_u32, 0_u32, 3_u32];
    assert!(Reader::new(&bytes).read::<ErrorStatus<'_>>().is_err());
    let bytes = wire![0_u32, u32::MAX, 0_u32, 0_u32, 3_u32];
    let status = Reader::new(&bytes).read::<ErrorStatus<'_>>();
    assert_eq!(status.unwrap().raw_data, []);
}

#[test]
fn only_newer_sections_carry_a_time() {
    let section = ErrorSection {
        revision: 0x0201,
        time: Some(ErrorTime::default()),
        ..ErrorSection::default()
    };
    assert_eq!(refuse(&section), Error::ValueOutOfRange);
}

#[test]
fn a_status_block_cannot_count_too_many_sections() {
    let sections = vec![ErrorSection::default(); 1024];
    let status = ErrorStatus {
        sections: List::new(&sections),
        ..ErrorStatus::default()
    };
    assert_eq!(refuse(&status), Error::ValueOutOfRange);
}

#[test]
fn every_field_has_its_place() {
    positions! {
        SectionFlags {
            is_primary = 0,
            has_containment_warning = 1,
            has_reset = 2,
            exceeds_threshold = 3,
            is_resource_inaccessible = 4,
            is_latent = 5,
            is_propagated = 6,
            has_overflowed = 7,
        }
    }
}
