// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::eir`.

use super::*;
use crate::uuid::service;
use alloc::vec;

#[test]
fn responses_say_names_classes_and_services() {
    let data = [
        // Flags.
        2, 0x01, 0x06, //
        // A shortened name, then the complete one.
        4, 0x08, b'W', b'H', b'-', //
        11, 0x09, b'W', b'H', b'-', b'1', b'0', b'0', b'0', b'X', b'M', b'4', //
        // Audio sink and handsfree, as 16-bit UUIDs.
        5, 0x03, 0x0B, 0x11, 0x1E, 0x11, //
        // Class: headphones.
        4, 0x0D, 0x04, 0x04, 0x24, //
        2, 0x0A, 0xF8, //
        // Padding.
        0, 0, 0,
    ];
    let eir = Eir::parse(&data);
    assert_eq!(eir.name.as_deref(), Some("WH-1000XM4"));
    assert!(eir.name_complete);
    assert!(eir.lists(service::AUDIO_SINK) && eir.lists(service::HANDSFREE));
    assert_eq!(eir.class, Some(Class(0x240404)));
    assert_eq!(eir.tx_power, Some(-8));
}

#[test]
fn damaged_responses_give_what_they_can() {
    // A field running past the end: the fields before it stay.
    let eir = Eir::parse(&[5, 0x09, b'B', b'o', b's', b'e', 9, 0x03, 0x0B]);
    assert_eq!(eir.name.as_deref(), Some("Bose"));
    assert!(eir.uuids.is_empty());
    // A class of the wrong size is not a class.
    assert_eq!(Eir::parse(&[3, 0x0D, 1, 2]).class, None);
    // UUIDs beyond the bound are dropped, repeats kept once.
    let mut many = vec![0x41u8, 0x03];
    for i in 0..32u16 {
        many.extend_from_slice(&(0x1100 + i).to_le_bytes());
    }
    many.extend_from_slice(&[0x00, 0x11]);
    many[0] = (many.len() - 1) as u8;
    let eir = Eir::parse(&many);
    assert_eq!(eir.uuids.len(), MAX_UUIDS);
    assert!(Eir::parse(&[]).name.is_none());
}

#[test]
fn names_are_cleaned_for_showing() {
    assert_eq!(clean_name(b"  Car\x07 kit \0\0garbage").as_deref(), Some("Car kit"));
    assert_eq!(clean_name(b"Caf\xc3\xa9 \xff").as_deref(), Some("Café \u{fffd}"));
    assert_eq!(clean_name(b"\0name"), None);
    assert_eq!(clean_name(b"   "), None);
    assert_eq!(clean_name(&[b'a'; 300]).map(|n| n.len()), Some(MAX_NAME));
}
