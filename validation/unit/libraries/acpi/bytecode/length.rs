// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the package length: every width, every boundary and every malformed lead byte.

use acpi::bytecode::length::PackageLength;
use acpi::foundation::error::Error;
use acpi::foundation::reader::Reader;

use crate::{Randomness, assert_round_trip, encode};

#[test]
fn boundaries_use_the_shortest_form() {
    let cases: [(u32, &[u8]); 9] = [
        (0, &[0x00]),
        (0x3F, &[0x3F]),
        (0x40, &[0x40, 0x04]),
        (0x0FFF, &[0x4F, 0xFF]),
        (0x1000, &[0x80, 0x00, 0x01]),
        (0x000F_FFFF, &[0x8F, 0xFF, 0xFF]),
        (0x0010_0000, &[0xC0, 0x00, 0x00, 0x01]),
        (0x0123_4567, &[0xC7, 0x56, 0x34, 0x12]),
        (0x0FFF_FFFF, &[0xCF, 0xFF, 0xFF, 0xFF]),
    ];
    for (value, bytes) in cases {
        let length: PackageLength = assert_round_trip(bytes);
        assert_eq!(length.value(), value);
        assert_eq!(Ok(length), PackageLength::new(value));
    }
    assert_eq!(PackageLength::new(0x1000_0000), Err(Error::ValueOutOfRange));
}

#[test]
fn overlong_forms_are_understood() {
    let length: PackageLength = Reader::new(&[0xC5, 0, 0, 0]).read().unwrap();
    assert_eq!(length.value(), 5);
}

#[test]
fn reserved_bits_are_refused() {
    for lead in 0x40..=0xFF_u8 {
        let outcome = Reader::new(&[lead, 1, 2, 3]).read::<PackageLength>();
        assert_eq!(outcome.is_ok(), lead & 0x30 == 0, "{lead:#X}");
    }
}

#[test]
fn enclosures_count_themselves() {
    let mut randomness = Randomness::new(1);
    let samples = (0..5000).chain((0..2000).map(|_| randomness.below(0x0FFF_FF00)));
    for content in samples {
        let length = PackageLength::enclosing(content).unwrap();
        let width = encode(&length).len();
        assert_eq!(usize::try_from(length.value()).unwrap(), content + width);
    }
    assert!(PackageLength::enclosing(0x0FFF_FFFB).is_ok());
    assert_eq!(
        PackageLength::enclosing(0x0FFF_FFFC),
        Err(Error::ValueOutOfRange)
    );
    assert_eq!(
        PackageLength::enclosing(usize::MAX),
        Err(Error::ValueOutOfRange)
    );
}

#[test]
fn opening_never_leaves_the_data() {
    let mut reader = Reader::at(&[3, 0xAA, 0xBB, 0xCC], 100);
    let content = PackageLength::open(&mut reader).unwrap();
    assert_eq!(
        (content.remaining(), content.position()),
        (&[0xAA, 0xBB][..], 101)
    );
    assert_eq!((reader.remaining(), reader.position()), (&[0xCC][..], 103));
    let open = |bytes: &[u8]| {
        PackageLength::open(&mut Reader::new(bytes)).map(|content| content.position())
    };
    assert_eq!(open(&[5, 0]), Err(Error::UnexpectedEnd { position: 0 }));
    assert_eq!(open(&[0]), Err(Error::InvalidStructure { position: 0 }));
    assert_eq!(
        open(&[0x41, 0, 0]),
        Err(Error::InvalidStructure { position: 0 })
    );
    assert_eq!(open(&[]), Err(Error::UnexpectedEnd { position: 0 }));
    assert_eq!(open(&[0x40]), Err(Error::UnexpectedEnd { position: 1 }));
}
