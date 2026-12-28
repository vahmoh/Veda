// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wlan::profile`.

use super::*;
use alloc::vec;

fn sample() -> Vec<Profile> {
    vec![
        Profile {
            ssid: b"Veda Home".to_vec(),
            security: Security::Wpa2Personal,
            passphrase: Some("correct horse battery".into()),
            auto_connect: true,
            hidden: false,
            sae_used: false,
            last_connected: 1_790_000_000,
        },
        Profile {
            ssid: vec![0xFF, 0x00, b'=', b'\n'],
            security: Security::Wpa3Personal,
            passphrase: Some("=\n# not a comment".replace('\n', " ")),
            auto_connect: false,
            hidden: true,
            sae_used: true,
            last_connected: 0,
        },
        Profile {
            ssid: b"Cafe".to_vec(),
            security: Security::Open,
            passphrase: None,
            auto_connect: true,
            hidden: false,
            sae_used: false,
            last_connected: 5,
        },
    ]
}

#[test]
fn profiles_round_trip() {
    let p = sample();
    let text = serialize(&p);
    assert_eq!(parse(text.as_bytes()), p);
    assert!(!text.contains("correct horse"), "passphrases are not stored as plain text lines");
}

#[test]
fn damaged_entries_are_skipped() {
    let mut text = serialize(&sample());
    // A block without an end, a block with a bad SSID, one with a
    // passphrase that is too short, one secured without a passphrase,
    // an unsupported security, a duplicate, and garbage.
    text.push_str("network\nssid=zz\nsecurity=wpa2\npassphrase=3132333435363738\nend\n");
    text.push_str("network\nssid=41\nsecurity=wpa2\npassphrase=31\nend\n");
    text.push_str("network\nssid=42\nsecurity=wpa2\nend\n");
    text.push_str("network\nssid=43\nsecurity=wep\npassphrase=3132333435363738\nend\n");
    text.push_str("network\nssid=4361666500\nsecurity=open\nend\n");
    text.push_str(&serialize(&sample()[..1]));
    text.push_str("\u{0}\u{1}garbage=\nnetwork\nssid=44\n");
    let got = parse(text.as_bytes());
    assert_eq!(got.len(), 4, "{got:?}");
    assert_eq!(got[3].ssid, b"Cafe\0");
    assert_eq!(&got[..3], &sample()[..]);
}

#[test]
fn limits_are_enforced() {
    let many: Vec<Profile> =
        (0..100u32).map(|i| Profile { ssid: alloc::format!("net{i}").into_bytes(), ..sample()[2].clone() }).collect();
    assert_eq!(parse(serialize(&many).as_bytes()).len(), MAX_PROFILES);
    // An oversized file is read only up to the limit.
    let mut big = serialize(&sample());
    big.push_str(&"#".repeat(MAX_FILE));
    assert_eq!(parse(big.as_bytes()).len(), 3);
    // Arbitrary bytes never panic.
    let mut s = 0x1234_5678u32;
    for _ in 0..500 {
        let mut buf = Vec::new();
        for _ in 0..(s % 400) {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            buf.push(b"network\nendssid=0123456789abcdef\n"[(s % 33) as usize]);
        }
        let _ = parse(&buf);
    }
}

#[test]
fn passphrase_rules() {
    assert!(valid_passphrase("12345678"));
    assert!(valid_passphrase(&"a".repeat(63)));
    assert!(!valid_passphrase(&"g".repeat(64)));
    assert!(valid_passphrase(&"aB3f".repeat(16)));
    assert!(!valid_passphrase("1234567"));
    assert!(!valid_passphrase("tab\tinside"));
    assert!(!valid_passphrase("caf\u{e9} au lait"));
    assert!(valid_ssid(b"x") && valid_ssid(&[0; 32]));
    assert!(!valid_ssid(b"") && !valid_ssid(&[0; 33]));
}
