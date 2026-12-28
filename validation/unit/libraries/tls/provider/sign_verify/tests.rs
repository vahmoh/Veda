// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `tls::provider::sign_verify`.

use alloc::vec::Vec;

use p256::ecdsa::signature::hazmat::PrehashSigner;

use super::*;
use crate::tests::support::hex;

fn check(alg: &Algorithm, public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    alg.verify_signature(public_key, message, signature).is_ok()
}

#[test]
fn ecdsa() {
    let message = b"ecdsa test message";
    let key256 = p256::ecdsa::SigningKey::from_slice(&[0x11; 32]).unwrap();
    let key384 = p384::ecdsa::SigningKey::from_slice(&[0x22; 48]).unwrap();
    let pub256 = key256.verifying_key().to_sec1_point(false).as_bytes().to_vec();
    let pub384 = key384.verifying_key().to_sec1_point(false).as_bytes().to_vec();
    let sign256 = |hash: MessageHash| -> Vec<u8> {
        let sig: p256::ecdsa::Signature = key256.sign_prehash(hash.digest(&[message]).as_ref()).unwrap();
        sig.to_der().as_bytes().to_vec()
    };
    let sign384 = |hash: MessageHash| -> Vec<u8> {
        let sig: p384::ecdsa::Signature = key384.sign_prehash(hash.digest(&[message]).as_ref()).unwrap();
        sig.to_der().as_bytes().to_vec()
    };
    for (alg, key, sig) in [
        (&ECDSA_P256_SHA256, &pub256, sign256(MessageHash::Sha256)),
        (&ECDSA_P256_SHA384, &pub256, sign256(MessageHash::Sha384)),
        (&ECDSA_P384_SHA256, &pub384, sign384(MessageHash::Sha256)),
        (&ECDSA_P384_SHA384, &pub384, sign384(MessageHash::Sha384)),
    ] {
        assert!(check(alg, key, message, &sig), "{alg:?}");
        assert!(!check(alg, key, b"other message", &sig));
        let mut bad = sig.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(!check(alg, key, message, &bad));
        // Truncations and garbage are rejected without a panic.
        for len in 0..sig.len() {
            assert!(!check(alg, key, message, &sig[..len]));
        }
        for len in 0..key.len() {
            assert!(!check(alg, &key[..len], message, &sig));
        }
    }
    // The hash must match the algorithm, and the key the curve.
    assert!(!check(&ECDSA_P256_SHA256, &pub256, message, &sign256(MessageHash::Sha384)));
    assert!(!check(&ECDSA_P384_SHA384, &pub256, message, &sign256(MessageHash::Sha384)));
    // Compressed points are not accepted.
    let compressed = key256.verifying_key().to_sec1_point(true).as_bytes().to_vec();
    assert!(!check(&ECDSA_P256_SHA256, &compressed, message, &sign256(MessageHash::Sha256)));
}

#[test]
fn ed25519_rfc8032() {
    // RFC 8032 section 7.1, test 2.
    let public = hex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c");
    let message = hex("72");
    let signature = hex(concat!(
        "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da",
        "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
    ));
    assert!(check(&ED25519, &public, &message, &signature));
    assert!(!check(&ED25519, &public, &hex("73"), &signature));
    let mut bad = signature.clone();
    bad[63] ^= 0x10;
    assert!(!check(&ED25519, &public, &message, &bad));
    assert!(!check(&ED25519, &public[..31], &message, &signature));
    assert!(!check(&ED25519, &public, &message, &signature[..63]));
    // A small-order public key is refused.
    let mut weak = [0u8; 32];
    weak[0] = 1;
    assert!(!check(&ED25519, &weak, &message, &signature));
}

#[test]
fn scheme_mapping() {
    // Every TLS scheme maps to algorithms that are in `all`.
    for (scheme, algs) in SUPPORTED_ALGORITHMS.mapping {
        assert!(!algs.is_empty(), "{scheme:?}");
        for alg in algs.iter() {
            assert!(
                SUPPORTED_ALGORITHMS.all.iter().any(|a| core::ptr::addr_eq(*a, *alg)),
                "{scheme:?} uses an algorithm missing from `all`"
            );
        }
    }
    assert_eq!(SUPPORTED_ALGORITHMS.mapping.len(), 9);
}

#[test]
fn digest_info_prefixes_have_the_right_lengths() {
    for hash in [MessageHash::Sha256, MessageHash::Sha384, MessageHash::Sha512] {
        let prefix = hash.digest_info_prefix();
        // SEQUENCE length covers the rest of the prefix and the hash.
        assert_eq!(usize::from(prefix[1]), prefix.len() - 2 + hash.len());
        assert_eq!(usize::from(prefix[prefix.len() - 1]), hash.len());
        assert_eq!(hash.digest(&[b"x"]).as_ref().len(), hash.len());
    }
}
