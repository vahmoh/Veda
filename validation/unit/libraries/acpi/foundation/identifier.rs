// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the compact identifiers, their byte order and the spellings they refuse.

use acpi::foundation::error::Error;
use acpi::foundation::identifier::{CompressedIdentifier, UniversallyUniqueIdentifier};

use crate::{Randomness, assert_round_trip};

#[test]
fn unique_identifiers_use_the_mixed_byte_order() {
    let text = "00112233-4455-6677-8899-aabbccddeeff";
    let identifier = UniversallyUniqueIdentifier::parse(text).unwrap();
    let bytes = [
        0x33, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE,
        0xFF,
    ];
    assert_eq!(identifier.bytes(), bytes);
    assert_eq!(identifier.as_bytes(), bytes);
    let digits = 0x0011_2233_4455_6677_8899_AABB_CCDD_EEFF;
    assert_eq!(UniversallyUniqueIdentifier::new(digits), identifier);
    assert_eq!(
        assert_round_trip::<UniversallyUniqueIdentifier>(&bytes),
        identifier
    );
    assert_eq!(
        format!("{identifier} {identifier:?}"),
        format!("{text} {text}")
    );
    assert_eq!(
        UniversallyUniqueIdentifier::parse(&text.to_uppercase()),
        Ok(identifier)
    );
}

#[test]
fn unique_identifiers_survive_the_round_trip() {
    let mut randomness = Randomness::new(2);
    for _ in 0..500 {
        let bytes = [(); 16].map(|()| randomness.byte());
        let identifier = UniversallyUniqueIdentifier::from_bytes(bytes);
        assert_eq!(
            UniversallyUniqueIdentifier::parse(&identifier.to_string()),
            Ok(identifier)
        );
    }
}

#[test]
fn malformed_unique_identifiers_are_refused() {
    for text in [
        "",
        "00112233-4455-6677-8899",
        "00112233-4455-6677-8899-aabbccddeeff-00",
        "00112233-4455-6677-8899-aabbccddeef",
        "00112233-4455-6677-8899-aabbccddeefff",
        "0011223-34455-6677-8899-aabbccddeeff",
        "001122-4455-6677-8899-aabbccddeeff",
        "00112233-4455-6677-889900-aabbccddeeff",
        "0011223g-4455-6677-8899-aabbccddeeff",
        "+0112233-4455-6677-8899-aabbccddeeff",
        "00112233445566778899aabbccddeeff",
        "{00112233-4455-6677-8899-aabbccddeeff}",
        "0011223é-4455-6677-8899-aabbccddeeff",
    ] {
        assert_eq!(
            UniversallyUniqueIdentifier::parse(text),
            Err(Error::InvalidText),
            "{text}"
        );
    }
}

#[test]
fn compressed_identifiers_have_the_specified_value() {
    let identifier = CompressedIdentifier::parse("PNP0C0A").unwrap();
    assert_eq!(identifier.value(), 0x0A0C_D041);
    assert_eq!(identifier.characters(), *b"PNP0C0A");
    assert_eq!(format!("{identifier} {identifier:?}"), "PNP0C0A PNP0C0A");
    assert_eq!(
        assert_round_trip::<CompressedIdentifier>(&[0x41, 0xD0, 0x0C, 0x0A]),
        identifier
    );
    assert_eq!(CompressedIdentifier::from_value(0x0A0C_D041), identifier);
    assert_eq!(CompressedIdentifier::parse("PNP0c0a"), Ok(identifier));
}

#[test]
fn malformed_compressed_identifiers_are_refused() {
    for text in [
        "", "PNP", "PNP0C0", "PNP0C0AA", "pnp0C0A", "PN00C0A", "PNPG000", "PNP+C0A", "éP0C0A",
    ] {
        assert_eq!(
            CompressedIdentifier::parse(text),
            Err(Error::InvalidText),
            "{text}"
        );
    }
}

#[test]
fn any_value_can_be_printed() {
    let mut randomness = Randomness::new(4);
    for _ in 0..500 {
        let bits = u32::try_from(randomness.next() >> 32).unwrap();
        let identifier = CompressedIdentifier::from_value(bits);
        assert_eq!(identifier.to_string().len(), 7);
    }
}
