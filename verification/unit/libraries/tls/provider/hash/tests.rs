// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `tls::provider::hash`.

use rustls::crypto::hash::Hash;
use rustls::crypto::hmac::Hmac;
use rustls::crypto::tls12::{Prf, PrfUsingHmac};

use super::*;
use crate::tests::support::hex;

#[test]
fn sha2_known_answers() {
    // FIPS 180-2 "abc" examples.
    assert_eq!(SHA256.hash(b"abc").as_ref(), hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
    assert_eq!(
        SHA384.hash(b"abc").as_ref(),
        hex("cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7")
    );
    // Incremental hashing, forks included, agrees with one-shot hashing.
    let mut ctx = SHA256.start();
    ctx.update(b"a");
    let fork = ctx.fork();
    ctx.update(b"bc");
    assert_eq!(ctx.fork_finish().as_ref(), SHA256.hash(b"abc").as_ref());
    assert_eq!(fork.finish().as_ref(), SHA256.hash(b"a").as_ref());
    assert_eq!(ctx.finish().as_ref(), SHA256.hash(b"abc").as_ref());
    assert_eq!((SHA256.output_len(), SHA384.output_len()), (32, 48));
}

#[test]
fn hmac_known_answers() {
    // RFC 4231 test case 2.
    let key = HMAC_SHA256.with_key(b"Jefe");
    assert_eq!(
        key.sign(&[b"what do ya want ", b"for nothing?"]).as_ref(),
        hex("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843")
    );
    let key = HMAC_SHA384.with_key(b"Jefe");
    assert_eq!(
        key.sign_concat(b"what do ya", &[b" want ", b"for "], b"nothing?").as_ref(),
        hex("af45d2e376484031617f78d2b58a6b1b9c7ef464f5a01b47e42ec3736322445e8e2240ca5e69e2c78b3239ecfab21649")
    );
    // RFC 4231 test case 6: a key longer than the block size.
    let key = HMAC_SHA256.with_key(&[0xaa; 131]);
    assert_eq!(
        key.sign(&[b"Test Using Larger Than Block-Size Key - Hash Key First"]).as_ref(),
        hex("60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54")
    );
}

#[test]
fn tls12_prf_known_answer() {
    // The TLS 1.2 PRF (P_SHA256) test vector published on the TLS
    // working group list (also used by rustls' own tests).
    let secret = hex("9bbe436ba940f017b17652849a71db35");
    let seed = hex("a0ba9f936cda311827a6f796ffd5198c");
    let mut out = [0u8; 100];
    PrfUsingHmac(&HMAC_SHA256).for_secret(&mut out, &secret, b"test label", &seed);
    assert_eq!(
        out.as_slice(),
        hex(concat!(
            "e3f229ba727be17b8d122620557cd453c2aab21d07c3d495329b52d4e61edb5a6b301791e90d35c9c9a46b4e14baf9af",
            "0fa022f7077def17abfd3797c0564bab4fbc91666e9def9b97fce34f796789baa48082d122ee42c5a72e5a5110fff70187",
            "347b66"
        ))
    );
}
