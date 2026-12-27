// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wlan::frame`.

use super::*;

#[test]
fn frame_control_fields() {
    let fc = FrameControl::from_bytes([0x88, 0x42]);
    assert_eq!((fc.ftype(), fc.subtype()), (ftype::DATA, 8));
    assert!(fc.is_qos_data() && fc.from_ds() && !fc.to_ds() && fc.protected());
    assert_eq!(header_len(fc), 26);
    let fc = FrameControl::from_bytes([0x88, 0x03 | 0x80]);
    assert_eq!(header_len(fc), 36);
    assert_eq!(header_len(FrameControl::new(ftype::MANAGEMENT, mgmt::BEACON)), 24);
    assert_eq!(FrameControl::new(ftype::MANAGEMENT, mgmt::AUTH).to_bytes(), [0xB0, 0x00]);
}

#[test]
fn headers_round_trip() {
    let f = data_to_ds(&[1; 6], &[2; 6], &[3; 6], 0x123, 0x0800, b"payload");
    let h = Header::parse(&f).unwrap();
    assert!(h.fc.to_ds());
    assert_eq!((h.addr1, h.addr2, h.addr3, h.seq, h.len), ([1; 6], [2; 6], [3; 6], 0x123, 24));
    assert_eq!(parse_snap(&f[24..]), Some((0x0800, &b"payload"[..])));
    assert!(Header::parse(&f[..23]).is_none());
    // Control frames and protocol version 1 are not parsed.
    assert!(Header::parse(&[0xD4, 0, 0, 0, 1, 2, 3, 4, 5, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).is_none());
    let mut v1 = f.clone();
    v1[0] |= 1;
    assert!(Header::parse(&v1).is_none());
}

#[test]
fn bodies() {
    let b = BeaconBody::build(77, 100, capab::ESS | capab::PRIVACY, &[0, 3, b'a', b'b', b'c']);
    let p = BeaconBody::parse(&b).unwrap();
    assert_eq!((p.timestamp, p.interval, p.capability, p.ies), (77, 100, 0x11, &[0, 3, b'a', b'b', b'c'][..]));
    let a = AuthBody::build(auth_alg::SAE, 1, status::SAE_HASH_TO_ELEMENT, &[9, 9]);
    assert_eq!(AuthBody::parse(&a).unwrap().rest, &[9, 9]);
    let r = AssocRespBody::build(0x11, 0, 5, &[]);
    assert_eq!(AssocRespBody::parse(&r).unwrap().aid, 5);
    assert_eq!(reason_code(&[3, 0]), Some(3));
    assert_eq!(reason_code(&[3]), None);
    assert!(AuthBody::parse(&[0; 5]).is_none());
    assert!(AssocReqBody::parse(&[0; 9], true).is_none());
}

#[test]
fn snap() {
    assert_eq!(parse_snap(&snap_header(0x8137)), Some((0x8137, &[][..])));
    assert_eq!(snap_header(0x8137)[5], 0xF8);
    assert!(parse_snap(&[0xAA, 0xAA, 0x03, 0x00, 0x00, 0x01, 0x08, 0x00]).is_none());
    assert!(parse_snap(&[0xAA, 0xAA, 0x03]).is_none());
}
