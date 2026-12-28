// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wlan::eapol`.

use super::*;

#[test]
fn frames_round_trip_and_sign() {
    let mut f = KeyFrame::new(2 | info::PAIRWISE | info::ACK, 7);
    f.key_len = 16;
    f.nonce = [0xAB; 32];
    f.data = pmkid_kde(&[1; 16]);
    let raw = f.encode();
    assert_eq!(raw.len(), FIXED_LEN + 22);
    assert_eq!(KeyFrame::parse(&raw).unwrap(), f);
    let kck = [5u8; 16];
    for algo in [KeyAlgo::Sha1, KeyAlgo::Sha256] {
        let signed = f.signed(algo, &kck);
        assert!(verify_mic(&signed, algo, &kck));
        let mut bad = signed.clone();
        bad[20] ^= 1;
        assert!(!verify_mic(&bad, algo, &kck));
        assert!(!verify_mic(&signed, algo, &[6u8; 16]));
    }
    // Trailing bytes after the 802.1X body are ignored.
    let mut padded = raw.clone();
    padded.extend_from_slice(&[0, 0, 0]);
    assert_eq!(KeyFrame::parse(&padded).unwrap(), f);
}

#[test]
fn mics_of_frames_too_short_for_one_do_not_verify() {
    // A buffer long enough for a MIC whose 802.1X body is not.
    let mut raw = KeyFrame::new(2 | info::MIC, 1).encode();
    raw[2..4].copy_from_slice(&10u16.to_be_bytes());
    assert!(!verify_mic(&raw, KeyAlgo::Sha1, &[1; 16]));
    raw[2..4].copy_from_slice(&0u16.to_be_bytes());
    assert!(!verify_mic(&raw, KeyAlgo::Sha256, &[1; 16]));
}

#[test]
fn malformed_frames() {
    assert_eq!(KeyFrame::parse(&[2, 3, 0]), Err(EapolError::Malformed));
    assert_eq!(KeyFrame::parse(&[2, 0, 0, 0]), Err(EapolError::NotKey));
    let mut raw = KeyFrame::new(0, 0).encode();
    raw[98] = 5; // key data length past the end
    assert_eq!(KeyFrame::parse(&raw), Err(EapolError::Malformed));
    let mut raw = KeyFrame::new(0, 0).encode();
    raw[4] = 254; // WPA1 descriptor
    assert_eq!(KeyFrame::parse(&raw), Err(EapolError::NotKey));
    let mut raw = KeyFrame::new(0, 0).encode();
    raw[3] = 0xFF; // body longer than the frame
    assert_eq!(KeyFrame::parse(&raw), Err(EapolError::Malformed));
}

#[test]
fn key_data() {
    let rsne = alloc::vec![48u8, 2, 1, 0];
    let mut d = rsne.clone();
    d.extend(gtk_kde(2, true, &[9; 16]));
    d.extend(igtk_kde(4, 77, &[8; 16]));
    pad(&mut d);
    assert!(d.len().is_multiple_of(8));
    let k = KeyData::parse(&d).unwrap();
    assert_eq!(k.rsne, alloc::vec![rsne]);
    assert_eq!(k.gtk, Some(Gtk { key_id: 2, tx: true, key: alloc::vec![9; 16] }));
    assert_eq!(k.igtk, Some(Igtk { key_id: 4, ipn: 77, key: [8; 16] }));
    assert_eq!(KeyData::parse(&[0xDD, 40, 0, 0]), Err(EapolError::Malformed));
    let mut short = alloc::vec![1u8, 2, 3];
    pad(&mut short);
    assert_eq!(short.len(), 16);
}
