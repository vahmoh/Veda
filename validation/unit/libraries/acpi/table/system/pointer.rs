// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the root system description pointer and of the search for it.

use acpi::foundation::error::Error;
use acpi::foundation::reader::Reader;
use acpi::foundation::text::FixedText;
use acpi::table::system::pointer::{FIRMWARE_IDENTIFIER, LEGACY_FIRMWARE_IDENTIFIER, RootPointer};

use crate::{assert_encoding, encode, refuse};

const LEGACY: RootPointer = RootPointer {
    manufacturer: FixedText::new(*b"TESTER"),
    revision: 0,
    root_table: 0x1234_5678,
    extended_root_table: None,
};

const EXTENDED: RootPointer = RootPointer {
    revision: 2,
    extended_root_table: Some(0x1122_3344_5566_7788),
    ..LEGACY
};

#[test]
fn both_forms_survive_the_trip() {
    let mut bytes = b"RSD PTR \0TESTER\0\x78\x56\x34\x12".to_vec();
    bytes[8] = bytes.iter().fold(0_u8, |sum, byte| sum.wrapping_sub(*byte));
    assert_encoding(&LEGACY, &bytes);
    let mut bytes = b"RSD PTR \0TESTER\x02\x78\x56\x34\x12\x24\0\0\0".to_vec();
    bytes.extend(0x1122_3344_5566_7788_u64.to_le_bytes());
    bytes.extend([0; 4]);
    bytes[8] = bytes[..20]
        .iter()
        .fold(0_u8, |sum, byte| sum.wrapping_sub(*byte));
    bytes[32] = bytes.iter().fold(0_u8, |sum, byte| sum.wrapping_sub(*byte));
    assert_encoding(&EXTENDED, &bytes);
    let displaced = [&[0xA5; 40][..], &bytes].concat();
    let mut reader = Reader::new(&displaced);
    reader.skip(40).unwrap();
    assert_eq!(reader.read(), Ok(EXTENDED));
    assert!(reader.is_empty());
}

#[test]
fn the_revision_decides_the_form() {
    let missing = RootPointer {
        extended_root_table: None,
        ..EXTENDED
    };
    assert_eq!(refuse(&missing), Error::ValueOutOfRange);
    let excessive = RootPointer {
        revision: 1,
        ..EXTENDED
    };
    assert_eq!(refuse(&excessive), Error::ValueOutOfRange);
}

#[test]
fn the_search_finds_only_sound_pointers() {
    for pointer in [LEGACY, EXTENDED] {
        let bytes = encode(&pointer);
        let mut memory = vec![0; 0x200];
        assert_eq!(RootPointer::search(&memory), None);
        memory[0x18..0x18 + bytes.len()].copy_from_slice(&bytes);
        assert_eq!(RootPointer::search(&memory), None);
        memory[0x40..0x40 + bytes.len()].copy_from_slice(&bytes);
        memory[0x50] ^= 1;
        memory[0x100..0x100 + bytes.len()].copy_from_slice(&bytes);
        assert_eq!(RootPointer::search(&memory), Some((0x100, pointer)));
    }
    assert_eq!(RootPointer::search(&[]), None);
    assert_eq!(RootPointer::search(b"RSD PTR "), None);
}

#[test]
fn damaged_pointers_are_refused() {
    let sound = encode(&EXTENDED);
    for position in 0..sound.len() {
        let mut bytes = sound.clone();
        bytes[position] ^= 0x40;
        let mut reader = Reader::new(&bytes);
        assert!(reader.read::<RootPointer>().is_err(), "{position}");
        assert_eq!(reader.position(), 0);
    }
    for length in [0_u32, 20, 35, 37, u32::MAX] {
        let mut bytes = sound.clone();
        bytes[20..24].copy_from_slice(&length.to_le_bytes());
        bytes[32] = 0;
        bytes[32] = bytes.iter().fold(0_u8, |sum, byte| sum.wrapping_sub(*byte));
        assert!(
            Reader::new(&bytes).read::<RootPointer>().is_err(),
            "{length}"
        );
    }
}

fn lengthen(length: usize) -> Vec<u8> {
    let mut bytes = encode(&EXTENDED);
    bytes.resize(length, 0xA5);
    bytes[20..24].copy_from_slice(&u32::try_from(length).unwrap().to_le_bytes());
    bytes[32] = 0;
    bytes[32] = bytes.iter().fold(0_u8, |sum, byte| sum.wrapping_sub(*byte));
    bytes
}

#[test]
fn longer_pointers_are_read_up_to_a_limit() {
    for length in [36, 48, 256] {
        let mut bytes = lengthen(length);
        assert_eq!(Reader::new(&bytes).read(), Ok(EXTENDED), "{length}");
        bytes[length - 1] ^= 1;
        let damaged = Reader::new(&bytes).read::<RootPointer>();
        assert!(damaged.is_err(), "{length}");
    }
    let endless = Reader::new(&lengthen(257)).read::<RootPointer>();
    assert_eq!(endless, Err(Error::InvalidStructure { position: 0 }));
}

#[test]
fn firmware_identifiers_match_the_specification() {
    assert_eq!(
        format!("{FIRMWARE_IDENTIFIER}"),
        "8868e871-e4f1-11d3-bc22-0080c73c8881"
    );
    assert_eq!(
        format!("{LEGACY_FIRMWARE_IDENTIFIER}"),
        "eb9d2d30-2d88-11d3-9a16-0090273fc14d"
    );
}
