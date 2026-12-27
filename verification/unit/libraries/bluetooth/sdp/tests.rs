// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::sdp`.

use super::*;
use alloc::vec;

#[test]
fn elements_round_trip() {
    let e = Element::Sequence(vec![
        Element::Uuid(Uuid::from_u16(0x0100)),
        Element::U16(0x0019),
        Element::Sequence(vec![Element::U32(7), Element::Bool(true), Element::I8(-3)]),
        Element::Text(b"Audio Source".to_vec()),
        Element::Uuid(Uuid::from_u32(0x1234_5678)),
        Element::Nil,
    ]);
    let bytes = e.to_vec();
    assert_eq!(Element::parse(&bytes), Ok((e, bytes.len())));
    // A long text takes a two-byte length.
    let long = Element::Text(vec![b'x'; 300]);
    let bytes = long.to_vec();
    assert_eq!(bytes[0], 0x26);
    assert_eq!(Element::parse(&bytes), Ok((long, bytes.len())));
}

#[test]
fn hostile_elements_are_refused() {
    assert_eq!(Element::parse(&[]), Err(SdpError::Truncated));
    // A sequence longer than the data.
    assert_eq!(Element::parse(&[0x35, 10, 0x08, 1]), Err(SdpError::Truncated));
    // A UUID of three bytes cannot be: the size index 5 means a length.
    assert_eq!(Element::parse(&[0x1D, 3, 1, 2, 3]), Err(SdpError::Malformed));
    // Sequences nested deeper than allowed: the innermost one level
    // too deep.
    let mut deep = vec![0x35u8, 0];
    for _ in 0..=MAX_DEPTH {
        let inner = deep.clone();
        deep = vec![0x35, inner.len() as u8];
        deep.extend_from_slice(&inner);
    }
    assert_eq!(Element::parse(&deep), Err(SdpError::TooLarge));
    // A four-byte length beyond the data.
    assert_eq!(Element::parse(&[0x37, 0xFF, 0xFF, 0xFF, 0xFF]), Err(SdpError::Truncated));
    // Reserved types are skipped by their length.
    assert_eq!(Element::parse(&[0x4D, 2, 9, 9]), Ok((Element::Other, 4)));
}

#[test]
fn pdus_say_their_length() {
    let p = pdu(pdu::SERVICE_SEARCH_REQUEST, 0x1234, &[1, 2, 3]);
    assert_eq!(p, [0x02, 0x12, 0x34, 0x00, 0x03, 1, 2, 3]);
    assert_eq!(split_pdu(&p), Ok((0x02, 0x1234, &[1u8, 2, 3][..])));
    assert_eq!(split_pdu(&p[..7]), Err(SdpError::Malformed));
    assert_eq!(split_pdu(&p[..3]), Err(SdpError::Truncated));
}
