// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the values every wire format is made of: integers, flags, slices and optional tails.

use std::net::Ipv6Addr;

use acpi::foundation::address::{AccessSize, GenericAddress};
use acpi::foundation::error::Error;
use acpi::foundation::reader::Reader;
use acpi::foundation::writer::Writer;

use crate::{assert_encoding, assert_round_trip, encode};

#[test]
fn integers_are_little_endian() {
    assert_eq!(assert_round_trip::<u8>(&[0x12]), 0x12);
    assert_eq!(assert_round_trip::<u16>(&[0x34, 0x12]), 0x1234);
    assert_eq!(
        assert_round_trip::<u32>(&[0x78, 0x56, 0x34, 0x12]),
        0x1234_5678
    );
    assert_eq!(
        assert_round_trip::<u64>(&[1, 0, 0, 0, 0, 0, 0, 0x80]),
        0x8000_0000_0000_0001
    );
    assert_eq!(assert_round_trip::<i16>(&[0xFE, 0xFF]), -2);
    assert!(assert_round_trip::<bool>(&[1]));
    assert!(Reader::new(&[7]).read::<bool>().unwrap());
}

#[test]
fn internet_addresses_keep_the_order_of_the_network() {
    let address = Ipv6Addr::new(0x2001, 0xDB8, 0, 0, 0, 0, 0, 1);
    let bytes = [0x20, 1, 0xD, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    assert_encoding(&address, &bytes);
    assert!(Reader::new(&bytes[1..]).read::<Ipv6Addr>().is_err());
}

#[test]
fn optional_tails_depend_on_the_remaining_data() {
    assert_eq!(assert_round_trip::<Option<u16>>(&[]), None);
    assert_eq!(assert_round_trip::<Option<u16>>(&[1, 0]), Some(1));
    let outcome = Reader::new(&[1]).read::<Option<u16>>();
    assert_eq!(outcome, Err(Error::UnexpectedEnd { position: 0 }));
}

#[test]
fn records_reject_truncation_everywhere() {
    let bytes = [0; 12];
    for length in 0..bytes.len() {
        let outcome = Reader::new(&bytes[..length]).read::<GenericAddress>();
        assert!(
            matches!(outcome, Err(Error::UnexpectedEnd { .. })),
            "{length}"
        );
    }
    let address = GenericAddress {
        access: AccessSize::Unknown(9),
        ..GenericAddress::default()
    };
    assert_eq!(encode(&address)[3], 9);
}

#[test]
fn slices_take_everything() {
    let mut reader = Reader::new(b"abc");
    assert_eq!(reader.read::<&[u8]>(), Ok(&b"abc"[..]));
    assert!(reader.is_empty());
    let mut writer = Writer::measuring();
    writer.write(&&b"abc"[..]).unwrap();
    assert_eq!(writer.position(), 3);
}
