// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::bluetooth`.

use super::*;
use alloc::vec;
use ipc::{Decode, Decoder, Encode, Encoder};

#[test]
fn addresses_read_as_written() {
    let a = [0x00, 0x1A, 0x7D, 0xDA, 0x71, 0x13];
    assert_eq!(format_address(&a), "00:1A:7D:DA:71:13");
    assert_eq!(parse_address("00:1a:7d:da:71:13"), Some(a));
    assert_eq!(parse_address("00:1A:7D:DA:71"), None);
    assert_eq!(parse_address("00:1A:7D:DA:71:13:00"), None);
    assert_eq!(parse_address("00:1A:7D:DA:71:1"), None);
    assert_eq!(parse_address("00:1A:7D:DA:71:GG"), None);
}

#[test]
fn names_and_pins() {
    assert!(valid_name("Veda"));
    assert!(valid_name("Café ☕"));
    assert!(!valid_name(""));
    assert!(!valid_name("   "));
    assert!(!valid_name("tab\there"));
    assert!(!valid_name(&"x".repeat(MAX_NAME + 1)));
    assert!(valid_pin("0000", false));
    assert!(!valid_pin("", false));
    assert!(!valid_pin("0000", true));
    assert!(valid_pin("0123456789abcdef", true));
    assert!(!valid_pin("12345678901234567", false));
}

#[test]
fn secrets_stay_out_of_debug() {
    let key = LinkKey { peer: [1, 2, 3, 4, 5, 6], kind: 7, value: [0xAB; 16], pin_length: 0 };
    let shown = alloc::format!("{key:?}");
    assert!(!shown.contains("171") && !shown.contains("AB") && !shown.contains("ab"), "{shown}");
    let pin = PairingAnswer::Pin { pin: "8642".into() };
    assert!(!alloc::format!("{pin:?}").contains("8642"));
}

#[test]
fn events_round_trip() {
    let ev = BluetoothEvent::PairingPrompt {
        device: 7,
        name: "WH-1000XM4".into(),
        prompt: PairingPrompt::Confirm { passkey: 123456, just_works: false },
    };
    let mut e = Encoder::new();
    ev.clone().encode(&mut e);
    let mut d = Decoder::new(&e.bytes, vec![]);
    assert_eq!(BluetoothEvent::decode(&mut d).unwrap(), ev);
    let key = LinkKey { peer: [9; 6], kind: 8, value: [3; 16], pin_length: 0 };
    let mut e = Encoder::new();
    key.clone().encode(&mut e);
    let mut d = Decoder::new(&e.bytes, vec![]);
    assert_eq!(LinkKey::decode(&mut d).unwrap(), key);
}
