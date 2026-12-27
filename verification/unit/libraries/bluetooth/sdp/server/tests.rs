// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::sdp::server`.

use super::*;
use crate::sdp::Search;

fn request(id: u8, params: &[u8]) -> Vec<u8> {
    pdu(id, 0x0042, params)
}

#[test]
fn a_search_finds_the_audio_source() {
    let server = Server::audio_source();
    let pattern = Element::Sequence(vec![Element::Uuid(Uuid::from_u16(service::AUDIO_SOURCE))]).to_vec();
    let mut params = pattern;
    params.extend_from_slice(&[0x00, 0x10, 0x00]);
    let answer = server.answer(&request(pdu::SERVICE_SEARCH_REQUEST, &params), 672);
    assert_eq!(answer, [0x03, 0x00, 0x42, 0x00, 0x09, 0, 1, 0, 1, 0x00, 0x01, 0x00, 0x01, 0x00]);
}

#[test]
fn a_device_reads_the_record_in_parts() {
    let server = Server::audio_source();
    // As a device would ask: every attribute of every record with L2CAP,
    // fifteen bytes at a time.
    let mut search = Search::new(&[Uuid::from_u16(protocol::L2CAP)], &[(0x0000, 0xFFFF)]);
    search.set_limit(15);
    let mut parts = 0;
    let records = loop {
        parts += 1;
        let answer = server.answer(&search.request(), 672);
        if let Some(records) = search.response(&answer).unwrap() {
            break records;
        }
    };
    assert!(parts > 5);
    assert_eq!(records.len(), 1);
    let r = &records[0];
    assert_eq!(r.classes(), [Uuid::from_u16(service::AUDIO_SOURCE)]);
    assert_eq!(r.protocol_version(protocol::AVDTP), Some(0x0103));
    assert_eq!(r.protocol_parameter(protocol::L2CAP), Some(0x0019));
    assert_eq!(r.profile_version(service::ADVANCED_AUDIO_DISTRIBUTION), Some(0x0104));
    assert_eq!(r.features(), Some(0x0001));
}

#[test]
fn no_answer_is_longer_than_the_channel_takes() {
    let server = Server::audio_source();
    let pattern = Element::Sequence(vec![Element::Uuid(Uuid::from_u16(protocol::L2CAP))]).to_vec();
    let every = Element::Sequence(vec![Element::U32(0x0000_FFFF)]).to_vec();
    // The least a channel takes (L2CAP's smallest MTU), and up to where
    // all of it fits.
    for mtu in 48..400 {
        let mut search = Search::new(&[Uuid::from_u16(protocol::L2CAP)], &[(0x0000, 0xFFFF)]);
        let records = loop {
            let answer = server.answer(&search.request(), mtu);
            assert!(answer.len() <= mtu, "{} bytes over a channel that takes {mtu}", answer.len());
            if let Some(records) = search.response(&answer).unwrap() {
                break records;
            }
        };
        assert_eq!(records.len(), 1);
        // The other two requests, whose answers go the same way.
        let handles = [&pattern[..], &[0xFF, 0xFF, 0]].concat();
        let attributes = [&0x0001_0001u32.to_be_bytes()[..], &[0xFF, 0xFF], &every, &[0]].concat();
        for (id, params) in [(pdu::SERVICE_SEARCH_REQUEST, handles), (pdu::SERVICE_ATTRIBUTE_REQUEST, attributes)] {
            let answer = server.answer(&request(id, &params), mtu);
            assert_eq!(answer[0], id + 1);
            assert!(answer.len() <= mtu, "{} bytes over a channel that takes {mtu}", answer.len());
        }
    }
}

#[test]
fn bad_requests_are_answered_with_errors() {
    let server = Server::audio_source();
    let error_of = |a: &[u8]| (a[0] == pdu::ERROR_RESPONSE).then(|| u16::from_be_bytes([a[5], a[6]]));
    // Shorter than its header says.
    let mut bad = request(pdu::SERVICE_SEARCH_REQUEST, &[1, 2, 3]);
    bad.pop();
    assert_eq!(error_of(&server.answer(&bad, 672)), Some(error::INVALID_PDU_SIZE));
    // An empty pattern.
    let params = [0x35, 0x00, 0x00, 0x10, 0x00];
    assert_eq!(error_of(&server.answer(&request(2, &params), 672)), Some(error::INVALID_SYNTAX));
    // A record that is not there.
    let mut params = vec![0, 0, 0, 9, 0x00, 0x40];
    params.extend_from_slice(&Element::Sequence(vec![Element::U32(0x0000_FFFF)]).to_vec());
    params.push(0);
    assert_eq!(error_of(&server.answer(&request(4, &params), 672)), Some(error::INVALID_RECORD_HANDLE));
    // A continuation past the end.
    let mut params = vec![0, 1, 0, 1, 0x00, 0x40];
    params.extend_from_slice(&Element::Sequence(vec![Element::U32(0x0000_FFFF)]).to_vec());
    params.extend_from_slice(&[2, 0x7F, 0xFF]);
    assert_eq!(error_of(&server.answer(&request(4, &params), 672)), Some(error::INVALID_CONTINUATION));
    // An unknown PDU.
    assert_eq!(error_of(&server.answer(&request(0x20, &[]), 672)), Some(error::INVALID_SYNTAX));
    // Not even a header: answered all the same.
    assert_eq!(error_of(&server.answer(&[], 672)), Some(error::INVALID_PDU_SIZE));
}
