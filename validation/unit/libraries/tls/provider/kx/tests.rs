// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `tls::provider::kx`.

use alloc::vec::Vec;

use super::*;
use crate::tests::support::{hex, test_fill};

/// "Randomness" that is the RFC 8448 client's X25519 private key.
fn rfc8448_client_key(buf: &mut [u8]) {
    buf.copy_from_slice(&hex("49af42ba7f7994852d713ef2784bcbcaa7911de26adc5642cb634540e7ea5005"));
}

#[test]
fn x25519_rfc8448() {
    let kx = KxGroup::new(Group::X25519, rfc8448_client_key).start().unwrap();
    assert_eq!(kx.group(), NamedGroup::X25519);
    assert_eq!(kx.pub_key(), hex("99381de560e4bd43d23d8e435a7dbafeb3c06e51c13cae4d5413691e529aaf2c"));
    let server = hex("c9828876112095fe66762bdbf7c672e156d6cc253b833df1dd69b1b04e751f0f");
    let shared = kx.complete(&server).unwrap();
    assert_eq!(shared.secret_bytes(), hex("8bd4054fb55b9d63fdfbacf9f04b9f0d35e6d63f537563efd46272900f89492d"));
}

#[test]
fn x25519_rejects_bad_shares() {
    let group = KxGroup::new(Group::X25519, test_fill);
    // Wrong lengths, and low-order points (all-zero shared secret).
    for bad in [Vec::new(), alloc::vec![9u8; 31], alloc::vec![9u8; 33], alloc::vec![0u8; 32], {
        let mut one = alloc::vec![0u8; 32];
        one[0] = 1;
        one
    }] {
        assert!(group.start().unwrap().complete(&bad).is_err(), "{bad:02x?}");
    }
}

/// Both sides of an exchange agree, for every group.
#[test]
fn exchanges_agree() {
    for group in Group::ALL {
        let group = KxGroup::new(group, test_fill);
        let (a, b) = (group.start().unwrap(), group.start().unwrap());
        assert_ne!(a.pub_key(), b.pub_key());
        let a_pub = a.pub_key().to_vec();
        let ab = a.complete(b.pub_key()).unwrap();
        let ba = b.complete(&a_pub).unwrap();
        assert_eq!(ab.secret_bytes(), ba.secret_bytes());
        assert!(!ab.secret_bytes().iter().all(|&x| x == 0));
    }
}

#[test]
fn nist_curves_reject_bad_points() {
    for (group, field) in [(Group::Secp256r1, 32), (Group::Secp384r1, 48)] {
        let group = KxGroup::new(group, test_fill);
        let other = group.start().unwrap().pub_key().to_vec();
        assert_eq!(other.len(), 1 + 2 * field);
        // Compressed form (not allowed in TLS), off-curve, truncated,
        // the point at infinity, garbage.
        let mut compressed = alloc::vec![0x02 | (other[2 * field] & 1)];
        compressed.extend_from_slice(&other[1..1 + field]);
        let mut off_curve = other.clone();
        off_curve[2 * field] ^= 1;
        for bad in [compressed, off_curve, other[..other.len() - 1].to_vec(), alloc::vec![0], alloc::vec![]] {
            assert!(group.start().unwrap().complete(&bad).is_err());
        }
        assert!(group.start().unwrap().complete(&other).is_ok());
    }
}

#[test]
fn scalar_out_of_range_is_retried_or_reported() {
    // Bytes that are never a valid scalar (all 0xff is above the order).
    fn all_ones(buf: &mut [u8]) {
        buf.fill(0xff);
    }
    assert!(KxGroup::new(Group::Secp256r1, all_ones).start().is_err());
    assert!(KxGroup::new(Group::Secp384r1, all_ones).start().is_err());
}
