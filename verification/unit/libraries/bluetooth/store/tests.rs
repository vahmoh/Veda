// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::store`.

use super::*;
use alloc::vec;

fn headphones() -> Paired {
    Paired {
        address: [0x00, 0x1B, 0x66, 0xAA, 0xBB, 0xCC],
        name: "WH-1000XM4".into(),
        class: 0x240404,
        key: Key(core::array::from_fn(|i| i as u8)),
        key_type: 4,
        pin_length: 0,
        audio: true,
        avdtp: Some(0x0103),
        auto_connect: true,
        last_connected: 1_790_000_000,
    }
}

#[test]
fn settings_round_trip() {
    let s = Settings { powered: false, name: Some("Vahid's PC".into()), devices: vec![headphones()] };
    let text = serialize(&s);
    assert!(text.contains("key=000102030405060708090a0b0c0d0e0f"));
    assert_eq!(parse(text.as_bytes()), s);
    assert_eq!(parse(b""), Settings::default());
}

#[test]
fn damage_loses_only_what_is_damaged() {
    let mut text = serialize(&Settings { devices: vec![headphones()], ..Settings::default() });
    // A device without a key, one with a short key, one cut off.
    text.push_str("device\naddress=11:22:33:44:55:66\nkeytype=4\nend\n");
    text.push_str("device\naddress=11:22:33:44:55:67\nkey=0011\nkeytype=4\nend\n");
    text.push_str("device\naddress=11:22:33:44:55:68\nkey=000102030405060708090a0b0c0d0e0f\n");
    // A repeat of the first device's address.
    text.push_str(&serialize(&Settings { devices: vec![headphones()], ..Settings::default() }));
    let s = parse(text.as_bytes());
    assert_eq!(s.devices, [headphones()]);
    // Not text at all.
    assert_eq!(parse(&[0xFF, 0xFE, 0x00]), Settings::default());
    // A name the computer may not have is not taken.
    assert_eq!(parse(b"name=0a\n").name, None);
}

#[test]
fn keys_stay_out_of_debug() {
    let shown = alloc::format!("{:?}", headphones());
    assert!(shown.contains("Key(..)") && !shown.contains("15"), "{shown}");
}
