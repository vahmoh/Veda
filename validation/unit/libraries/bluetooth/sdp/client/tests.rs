// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::sdp::client`.

use super::*;
use crate::sdp::pdu as p;
use alloc::vec;

#[test]
fn answers_to_other_questions_are_refused() {
    let mut s = Search::new(&[Uuid::from_u16(0x0100)], &[(1, 1)]);
    let req = s.request();
    assert_eq!(req[0], p::SERVICE_SEARCH_ATTRIBUTE_REQUEST);
    // Another transaction.
    let other = super::super::pdu(p::SERVICE_SEARCH_ATTRIBUTE_RESPONSE, 9, &[0, 0, 0]);
    assert_eq!(s.response(&other), Err(SdpError::Unexpected));
    // An error response.
    let error = super::super::pdu(p::ERROR_RESPONSE, 1, &[0x00, 0x03]);
    assert_eq!(s.response(&error), Err(SdpError::Refused(3)));
    // A byte count beyond the parameters.
    let bad = super::super::pdu(p::SERVICE_SEARCH_ATTRIBUTE_RESPONSE, 1, &[0, 9, 0x35]);
    assert_eq!(s.response(&bad), Err(SdpError::Truncated));
}

#[test]
fn records_are_read_for_versions() {
    let record = Element::Sequence(vec![
        Element::U16(attribute::SERVICE_CLASS_ID_LIST),
        Element::Sequence(vec![Element::Uuid(Uuid::from_u16(0x110B))]),
        Element::U16(attribute::PROTOCOL_DESCRIPTOR_LIST),
        Element::Sequence(vec![
            Element::Sequence(vec![Element::Uuid(Uuid::from_u16(0x0100)), Element::U16(0x0019)]),
            Element::Sequence(vec![Element::Uuid(Uuid::from_u16(0x0019)), Element::U16(0x0102)]),
        ]),
    ]);
    let lists = Element::Sequence(vec![record]).to_vec();
    let mut params = (lists.len() as u16).to_be_bytes().to_vec();
    params.extend_from_slice(&lists);
    params.push(0);
    let mut s = Search::new(&[Uuid::from_u16(0x0100)], &[(0, 0xFFFF)]);
    s.request();
    let answer = super::super::pdu(p::SERVICE_SEARCH_ATTRIBUTE_RESPONSE, 1, &params);
    let records = s.response(&answer).unwrap().unwrap();
    assert_eq!(records[0].classes(), [Uuid::from_u16(0x110B)]);
    assert_eq!(records[0].protocol_version(0x0019), Some(0x0102));
    assert_eq!(records[0].profile_version(0x110D), None);
    assert_eq!(records[0].features(), None);
}
