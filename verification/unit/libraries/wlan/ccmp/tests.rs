// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wlan::ccmp`.

use super::*;
use crate::crypto::tests::hex;

/// The eight CCMP test MPDUs of IEEE 802.11i (D7.0, I.7.4), as
/// published in FreeBSD's net80211 regression tests: key, plaintext
/// MPDU, and the encrypted MPDU (whose CCMP header carries the PN and
/// key id).
const VECTORS: [(&str, &str, &str); 8] = [
    (
        "c97c1f67ce371185514a8a19f2bdd52f",
        "0848c32c0fd2e128a57c5030f1844408abaea5b8fcba8033f8ba1a55d02f85ae967bb62fb6cda8eb7e78a050",
        "0848c32c0fd2e128a57c5030f1844408abaea5b8fcba80330ce70020769703b5f3d0a2fe9a3dbf2342a643e43246e80c3c04d0197845ce0b16f97623",
    ),
    (
        "8f7a053fa577a5597529272097a603d5",
        "38c06a51ea100c846850eec1762c88deaf2ee9f46a07e0cc83a0634b5ed7627eb9df225e05740342de194117",
        "38c06a51ea100c846850eec1762c88deaf2ee9f46a07e0ccea9700a0bacbf331814b6965d05bf2b2ed38d4beb069fe82714a610b542fbf8da06aa4ae",
    ),
    (
        "40cfb7a62e88013bd6d3affcc191041e",
        "b8c8dc61d9577df763c8b6a88adf3691dc4a8bca94dd608220852c1bd036831c95496c5f4dbf3d559e72de802a18",
        "b8c8dc61d9577df763c8b6a88adf3691dc4a8bca94dd60822085aea500a0f3a0dc2f89d8580340b626a0b6d4d013bf18f291b89646c8fd1f1f61a9fb4bb3",
    ),
    (
        "8c89a2ebc96c7602707fcf24b32d3833",
        "a8ca3a11712a9ddf11db8ef82273470159140dd646a2c02f67a54fad2b1c290fa5ebd872fbc3f3a074898f8b2fbb",
        "a8ca3a11712a9ddf11db8ef82273470159140dd646a2c02f67a5e30f00205aa570f69d59b15f371448c230f4d739052e13ab3b1a7b1031fc88004f35ee3d",
    ),
    (
        "a574d5143bb25efddeff30122fdfd066",
        "88da184145dec69a7480f351946bc96be276fbe6c12780f24b1928969b954f263a8018a9ef70a8b051462481922e",
        "88da184145dec69a7480f351946bc96be276fbe6c12780f24b19370e00a03ce0ffa7eb4ae4956a801da9624b7e0c18b23e615ec03af6ce0c3be197d305eb",
    ),
    (
        "f71eea4e1f58804b9717230ad0614641",
        "8852e11f5af28430fdabbff943b9f9a6ab1d98c7fe7350713d6aabfda22d3a0bfc9cc1fc079363c2fca143e6eb1d",
        "8852e11f5af28430fdabbff943b9f9a6ab1d98c7fe7350713d6a89890060a4ec816b9a709b60a39d40b1dfb612e18b5f114badb6cc86309a8d5c466bbb71",
    ),
    (
        "1bdb34980e038124a1db1a892bec366a",
        "187981469b50f4fd56f6efec9520169183570c4ccdee20a098beca86f4b38da20cfdf24724c58eb835665339",
        "187981469b50f4fd56f6efec9520169183570c4ccdee20a023e700e07340ec5e12c537ebf3ab584ef1fef9a1f3547a8c13b3225a2d0957ecfabe95b9",
    ),
    (
        "6eac1bf54bd54edb2321754303024c71",
        "b8d94c72552d5f72bb70ca3f3aae60c48ba9b5f82c2f50eb2a5557cb5c0e5fcd885e9a4239e9b9cad60d64375979",
        "b8d94c72552d5f72bb70ca3f3aae60c48ba9b5f82c2f50eb2a55ddcc00a06e99fdce4bf281ef8ec7739f91591b97a87dc14b3fa174626dba8ef7f08087dd",
    ),
];

#[test]
fn ieee_ccmp_test_mpdus() {
    let mut checked = 0;
    for (i, (key, plain, enc)) in VECTORS.iter().enumerate() {
        let tk: [u8; 16] = hex(key).try_into().unwrap();
        let plain = hex(plain);
        let enc = hex(enc);
        // MPDUs 3, 4, 5 and 8 are QoS data frames with the Order bit
        // set. They predate 802.11n, which made that combination mean
        // that an HT Control field follows the header (and masks the
        // Order bit in the AAD), so under the current standard they
        // parse differently; the other four cover the construction.
        let fc = FrameControl::from_bytes([plain[0], plain[1]]);
        if fc.is_qos_data() && fc.order() {
            continue;
        }
        checked += 1;
        let (pn, key_id) = ccmp_header(&enc).expect("CCMP header");
        let out = ccmp_encrypt(&tk, &plain, pn, key_id).unwrap();
        assert_eq!(out, enc, "test MPDU {} encrypts differently", i + 1);
        let (dec, dpn) = ccmp_decrypt(&tk, &enc).unwrap();
        assert_eq!(dpn, pn);
        let mut expect = plain.clone();
        expect[1] &= !0x40;
        assert_eq!(dec, expect, "test MPDU {} decrypts differently", i + 1);
    }
    assert_eq!(checked, 4);
}

#[test]
fn tampering_is_detected() {
    let (key, _, enc) = VECTORS[0];
    let tk: [u8; 16] = hex(key).try_into().unwrap();
    let enc = hex(enc);
    for pos in [4usize, 10, 16, 22, 24, 32, 40, enc.len() - 1] {
        let mut bad = enc.clone();
        bad[pos] ^= 0x01;
        assert!(ccmp_decrypt(&tk, &bad).is_err(), "flipping byte {pos} went unnoticed");
    }
    // Retry, power management and more-data bits are masked: changing
    // them must not break the MIC (retransmissions set Retry).
    let mut retry = enc.clone();
    retry[1] ^= 0x08 | 0x10 | 0x20;
    assert!(ccmp_decrypt(&tk, &retry).is_ok());
    assert_eq!(ccmp_decrypt(&tk, &enc[..30]), Err(CcmpError::Malformed));
    let mut wrong = tk;
    wrong[0] ^= 1;
    assert_eq!(ccmp_decrypt(&wrong, &enc), Err(CcmpError::BadMic));
}

#[test]
fn control_frames_are_not_ccmp_frames() {
    let tk = [7u8; 16];
    // An ACK and a block ack request, Protected bit set, long enough to
    // hold a CCMP header (Ext IV set) and MIC: control frames have no
    // header CCMP protects.
    for fc in [[0xd4, 0x40], [0x84, 0x40]] {
        let mut frame = fc.to_vec();
        frame.resize(64, 0xff);
        assert_eq!(ccmp_decrypt(&tk, &frame), Err(CcmpError::Malformed));
        assert_eq!(ccmp_header(&frame), None);
        assert_eq!(ccmp_encrypt(&tk, &frame, 1, 0), None);
    }
}

/// IEEE 802.11-2012, M.9.1: BIP with a broadcast deauthentication.
#[test]
fn bip_round_trip() {
    let igtk: [u8; 16] = hex("4ea9543e09cf2b1eca66ffc58bdecbcf").try_into().unwrap();
    let frame = hex("c0000000ffffffffffff02000000000002000000000009000200");
    let prot = bip_protect(&igtk, &frame, 4, 4).unwrap();
    assert_eq!(prot.len(), frame.len() + MMIE_LEN);
    assert_eq!(bip_mmie(&prot), Some((4, 4)));
    assert_eq!(bip_verify(&igtk, &prot), Some(frame.as_slice()));
    let mut bad = prot.clone();
    bad[25] ^= 1;
    assert_eq!(bip_verify(&igtk, &bad), None);
    // Retry is masked in the AAD.
    let mut retry = prot.clone();
    retry[1] |= 0x08;
    assert!(bip_verify(&igtk, &retry).is_some());
}

/// IEEE 802.11-2012, M.9.2: a CCMP-protected unicast deauthentication
/// (management frame protection) survives a round trip and sets the
/// nonce's management flag (a data-frame nonce must not verify).
#[test]
fn protected_management_frame() {
    let tk: [u8; 16] = hex("66ed21042f9f26d7115706e40414cf2e").try_into().unwrap();
    let frame = hex("c000000002000000010002000000000002000000000060000200");
    let enc = ccmp_encrypt(&tk, &frame, 1, 0).unwrap();
    let (dec, pn) = ccmp_decrypt(&tk, &enc).unwrap();
    assert_eq!((dec, pn), (frame.clone(), 1));
    // The same bytes framed as data (type 2) must fail: the nonce
    // differs, so a management frame cannot be replayed as data.
    let mut as_data = enc.clone();
    as_data[0] = 0x08;
    assert!(ccmp_decrypt(&tk, &as_data).is_err());
}
