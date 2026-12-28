// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::wlan`.

use super::*;
use alloc::vec;
use ipc::{Decode, Decoder, Encode, Encoder};

#[test]
fn ssids_display_safely() {
    assert_eq!(ssid_display(b"Cafe WiFi"), "Cafe WiFi");
    assert_eq!(ssid_display("Café ☕".as_bytes()), "Café ☕");
    assert_eq!(ssid_display(b"bad\xff\xfename"), "bad\\xff\\xfename");
    assert_eq!(ssid_display(b"tab\there"), "tab\\u{9}here");
    assert_eq!(ssid_display(b""), "");
}

#[test]
fn bars() {
    assert_eq!(signal_bars(-40), 4);
    assert_eq!(signal_bars(-60), 3);
    assert_eq!(signal_bars(-70), 2);
    assert_eq!(signal_bars(-80), 1);
    assert_eq!(signal_bars(-95), 0);
}

#[test]
fn requests_round_trip() {
    let r = ConnectRequest {
        ssid: Bytes(b"VedaNet".to_vec()),
        security: Some(Security::Wpa3Personal),
        passphrase: Some("correct horse".into()),
        save: true,
        auto_connect: true,
        hidden: false,
    };
    let mut e = Encoder::new();
    r.clone().encode(&mut e);
    let mut d = Decoder::new(&e.bytes, vec![]);
    assert_eq!(ConnectRequest::decode(&mut d).unwrap(), r);
    assert!(Security::Wpa2Wpa3Personal.supported());
    assert!(!Security::Wep.supported());
}
