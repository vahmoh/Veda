// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::keys`.

use alloc::string::ToString;

use super::*;

fn key(n: u8) -> SecretKey {
    SecretKey::from_seed(&[n; 32])
}

#[test]
fn keys_sign_and_check() {
    let (a, b) = (key(1), key(2));
    let signature = a.sign(b"an index");
    assert!(a.public().verify(b"an index", &signature));
    assert!(!a.public().verify(b"another index", &signature));
    assert!(!b.public().verify(b"an index", &signature));
    // Ed25519's signatures are the same every time.
    assert_eq!(a.sign(b"an index"), signature);
    let mut bent = signature;
    bent[10] ^= 1;
    assert!(!a.public().verify(b"an index", &bent));
}

#[test]
fn public_keys_are_written_in_base64() {
    let public = key(7).public();
    let text = public.to_string();
    assert!(text.starts_with("ed25519:") && text.len() == 8 + 44, "{text}");
    let back = PublicKey::parse(&text).unwrap();
    assert_eq!(back, public);
    assert_eq!(back.fingerprint().len(), 16);
    assert_eq!(back.id(), Digest::of(&public.bytes()));
    for bad in ["", "ed25519:", "rsa:AAAA", "ed25519:AAAA", &text[..text.len() - 4], &text.replace("ed25519:", "")] {
        assert!(PublicKey::parse(bad).is_err(), "{bad:?}");
    }
    // The identity point is of small order: refused.
    let mut identity = [0u8; 32];
    identity[0] = 1;
    assert!(PublicKey::from_bytes(&identity).unwrap_err().to_string().contains("small order"));
}

#[test]
fn secret_keys_are_files_of_one_line() {
    let secret = key(9);
    let text = secret.to_text();
    assert!(text.contains(&secret.public().to_string()));
    let back = SecretKey::parse(&text).unwrap();
    assert_eq!(back.public(), secret.public());
    assert!(SecretKey::parse("ed25519-secret:AAAA").is_err());
    assert!(SecretKey::parse(&alloc::format!("{}\n{}", text.as_str(), text.as_str())).is_err());
    assert!(SecretKey::parse(&secret.public().to_string()).is_err());
    assert!(!alloc::format!("{secret:?}").contains("secret:"));
}
