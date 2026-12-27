// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wlan::crypto`.

use super::*;
use alloc::vec::Vec;

/// The bytes of a test vector's hexadecimal digits (spaces allowed).
pub fn hex(s: &str) -> Vec<u8> {
    let s: alloc::string::String = s.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    base16ct::mixed::decode_vec(s).unwrap()
}

/// IEEE 802.11-2020, J.4 (via hostap's crypto module tests).
#[test]
fn passphrase_to_psk() {
    assert_eq!(
        pbkdf2_psk(b"password", b"IEEE").as_slice(),
        hex("f42c6fc52df0ebef9ebb4b90b38a5f902e83fe1b135a70e23aed762e9710a12e").as_slice()
    );
    assert_eq!(
        pbkdf2_psk(b"ThisIsAPassword", b"ThisIsASSID").as_slice(),
        hex("0dc0d6eb90555ed6419756b9a15ec3e3209b63df707dd508d14581f8982721af").as_slice()
    );
    assert_eq!(
        pbkdf2_psk(&[b'a'; 32], &[b'Z'; 32]).as_slice(),
        hex("becb93866bb8c3832cb777c2f559807c8c59afcb6eae734885001300a981cc62").as_slice()
    );
    assert_eq!(psk_from_hex(&"0f".repeat(32)), Some([0x0f; 32]));
    assert_eq!(psk_from_hex(&"aB".repeat(32)), Some([0xab; 32]));
    assert_eq!(psk_from_hex("zz"), None);
    assert_eq!(psk_from_hex(&"0g".repeat(32)), None);
    assert_eq!(psk_from_hex(&"0f".repeat(33)), None);
}

/// IEEE 802.11-2020, J.3 PRF test vectors.
#[test]
fn prf() {
    let mut out = [0u8; 64];
    prf_sha1(&[0x0b; 20], b"prefix", b"Hi There", &mut out);
    assert_eq!(
        out.as_slice(),
        hex("bcd4c650b30b9684951829e0d75f9d54b862175ed9f00606e17d8da35402ffee75df78c3d31e0f889f012120c0862beb67753e7439ae242edb8373698356cf5a")
            .as_slice()
    );
    prf_sha1(b"Jefe", b"prefix", b"what do ya want for nothing?", &mut out);
    assert_eq!(
        out.as_slice(),
        hex("51f4de5b33f249adf81aeb713a3c20f4fe631446fabdfa58244759ae58ef9009a99abf4eac2ca5fa87e692c440eb40023e7babb206d61de7b92f41529092b8fc")
            .as_slice()
    );
    prf_sha1(&[0xaa; 20], b"prefix", &[0xdd; 50], &mut out);
    assert_eq!(
        out.as_slice(),
        hex("e1ac546ec4cb636f9976487be5c86be17a0252ca5d8d8df12cfb0473525249ce9dd8d177ead710bc9b590547239107aef7b4abd43d87f0a68f1cbd9e2b6f7607")
            .as_slice()
    );
}

/// RFC 3394, 4.1.
#[test]
fn key_wrap() {
    let kek: [u8; 16] = hex("000102030405060708090A0B0C0D0E0F").try_into().unwrap();
    let data = hex("00112233445566778899AABBCCDDEEFF");
    let wrapped = aes_wrap(&kek, &data).unwrap();
    assert_eq!(wrapped, hex("1FA68B0A8112B447AEF34BD8FB5A7B829D3E862371D2CFE5"));
    assert_eq!(aes_unwrap(&kek, &wrapped).unwrap(), data);
    let mut bad = wrapped.clone();
    bad[5] ^= 1;
    assert_eq!(aes_unwrap(&kek, &bad), None);
    assert_eq!(aes_unwrap(&kek, &wrapped[..16]), None);
    assert_eq!(aes_wrap(&kek, &data[..12]), None);
}

/// RFC 4493, example 2.
#[test]
fn cmac() {
    let key: [u8; 16] = hex("2b7e151628aed2a6abf7158809cf4f3c").try_into().unwrap();
    assert_eq!(
        aes_cmac(&key, &[&hex("6bc1bee22e409f96e93d7e117393172a")]).as_slice(),
        hex("070a16b46b4d4144f79bdd9dd04a287c").as_slice()
    );
}

#[test]
fn ptk_derivation_is_symmetric() {
    let pmk = [7u8; 32];
    let (a, b) = ([2u8, 0, 0, 0, 0, 1], [2u8, 0, 0, 0, 0, 2]);
    let (n1, n2) = ([1u8; 32], [9u8; 32]);
    for algo in [KeyAlgo::Sha1, KeyAlgo::Sha256] {
        let p = derive_ptk(algo, &pmk, &a, &b, &n1, &n2);
        let q = derive_ptk(algo, &pmk, &b, &a, &n2, &n1);
        assert_eq!((p.kck, p.kek, p.tk), (q.kck, q.kek, q.tk));
    }
    assert_ne!(
        derive_ptk(KeyAlgo::Sha1, &pmk, &a, &b, &n1, &n2).tk,
        derive_ptk(KeyAlgo::Sha256, &pmk, &a, &b, &n1, &n2).tk
    );
}

#[test]
fn constant_time_compare() {
    assert!(ct_eq(b"abc", b"abc"));
    assert!(!ct_eq(b"abc", b"abd"));
    assert!(!ct_eq(b"abc", b"ab"));
}
