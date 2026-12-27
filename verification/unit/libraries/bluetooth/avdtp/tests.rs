// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::avdtp`.

use super::*;
use alloc::vec;

#[test]
fn messages_round_trip_and_fragments_reassemble() {
    let m = Message::command(5, signal::GET_CAPABILITIES, vec![0x04]);
    let bytes = m.encode();
    assert_eq!(bytes, [0x50, 0x02, 0x04]);
    let mut r = Reassembler::default();
    assert_eq!(r.push(&bytes), Ok(Some(m)));
    // An accept of DISCOVER in three packets.
    assert_eq!(r.push(&[0x36, 3, signal::DISCOVER, 0x04, 0x08]), Ok(None));
    assert_eq!(r.push(&[0x3A, 0x08, 0x00]), Ok(None));
    let m = r.push(&[0x3E, 0x0C, 0x08]).unwrap().unwrap();
    assert_eq!((m.label, m.kind, m.signal), (3, MessageType::Accept, signal::DISCOVER));
    assert_eq!(m.payload, [0x04, 0x08, 0x08, 0x00, 0x0C, 0x08]);
    // A continuation of nothing.
    assert_eq!(r.push(&[0x3A, 1]), Err(AvdtpError::Unexpected));
    // An end before all the packets the start announced.
    assert_eq!(r.push(&[0x36, 3, signal::DISCOVER]), Ok(None));
    assert_eq!(r.push(&[0x3E, 1]), Err(AvdtpError::Unexpected));
    // Too many packets announced.
    assert_eq!(r.push(&[0x36, 200, signal::DISCOVER]), Err(AvdtpError::TooLarge));
    assert_eq!(r.push(&[]), Err(AvdtpError::Truncated));
    assert_eq!(r.push(&[0x30]), Err(AvdtpError::Truncated));
}

#[test]
fn endpoints_and_capabilities_parse() {
    let sink = Endpoint { seid: 1, in_use: false, media: media::AUDIO, sink: true };
    let busy = Endpoint { seid: 2, in_use: true, media: media::AUDIO, sink: true };
    let mut payload = sink.encode().to_vec();
    payload.extend_from_slice(&busy.encode());
    assert_eq!(Endpoint::parse_list(&payload), Ok(vec![sink, busy]));
    assert_eq!(Endpoint::parse_list(&[0x04]), Err(AvdtpError::Truncated));
    // An endpoint numbered 0 is no endpoint.
    assert_eq!(Endpoint::parse_list(&[0x00, 0x08]), Ok(vec![]));

    let caps = vec![
        Capability::media_transport(),
        Capability::audio_codec(codec::SBC, &[0xFF, 0xFF, 2, 53]),
        Capability::delay_reporting(),
    ];
    let bytes = Capability::encode_list(&caps);
    assert_eq!(bytes, [1, 0, 7, 6, 0, 0, 0xFF, 0xFF, 2, 53, 8, 0]);
    let parsed = Capability::parse_list(&bytes).unwrap();
    assert_eq!(parsed, caps);
    assert_eq!(find(&parsed, category::MEDIA_CODEC).and_then(|c| c.codec()), Some((0, 0, &[0xFF, 0xFF, 2, 53][..])));
    // A media transport that says something, an unknown category, a
    // length beyond the payload, a category twice.
    assert_eq!(Capability::parse_list(&[1, 1, 0]), Err((1, error::BAD_MEDIA_TRANSPORT_FORMAT)));
    assert_eq!(Capability::parse_list(&[0x20, 0]), Err((0x20, error::BAD_SERV_CATEGORY)));
    assert_eq!(Capability::parse_list(&[7, 6, 0, 0]), Err((7, error::BAD_LENGTH)));
    assert_eq!(Capability::parse_list(&[1, 0, 1, 0]), Err((1, error::BAD_PAYLOAD_FORMAT)));
}
