// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The SDP server: this computer's service records, and the answers to the
//! three requests (Part B, 4.5 to 4.7) a device may send to find them.
//!
//! It keeps nothing between requests: a response that does not fit the
//! device's limit (or the channel's MTU) ends with a continuation state that
//! is where the next part starts, and the next request with it is answered
//! from the same records again.

use alloc::vec;
use alloc::vec::Vec;

use super::{Element, attribute, error, pdu, split_pdu};
use crate::uuid::{Uuid, protocol, service};

/// A service record: its handle and its attributes, by ascending id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub handle: u32,
    attributes: Vec<(u16, Element)>,
}

impl Record {
    pub fn new(handle: u32, mut attributes: Vec<(u16, Element)>) -> Record {
        attributes.retain(|(id, _)| *id != attribute::SERVICE_RECORD_HANDLE);
        attributes.push((attribute::SERVICE_RECORD_HANDLE, Element::U32(handle)));
        attributes.sort_by_key(|(id, _)| *id);
        Record { handle, attributes }
    }

    /// Whether every UUID of `pattern` is in one of the record's values.
    fn matches(&self, pattern: &[Uuid]) -> bool {
        let mut uuids = Vec::new();
        for (_, value) in &self.attributes {
            value.uuids(&mut uuids);
        }
        pattern.iter().all(|p| uuids.contains(p))
    }

    /// The attributes whose ids are in `ranges`, as the sequence of ids and
    /// values a response carries.
    fn attributes(&self, ranges: &[(u16, u16)]) -> Element {
        let mut out = Vec::new();
        for (id, value) in &self.attributes {
            if ranges.iter().any(|(lo, hi)| (lo..=hi).contains(&id)) {
                out.push(Element::U16(*id));
                out.push(value.clone());
            }
        }
        Element::Sequence(out)
    }
}

/// The records of this computer, and the answers to requests for them.
pub struct Server {
    records: Vec<Record>,
}

/// The most UUIDs a search pattern may have (Part B, 4.5.1), and attribute
/// ids or ranges a request may name.
const MAX_PATTERN: usize = 12;
const MAX_RANGES: usize = 256;
/// The shortest limit on attribute bytes a request may set.
const MIN_ATTRIBUTE_BYTES: usize = 7;

impl Server {
    pub fn new(records: Vec<Record>) -> Server {
        Server { records }
    }

    /// This computer's records: the SDP server's own, and an A2DP audio
    /// source's (A2DP, 5.3) whose AVDTP is 1.3 and A2DP 1.4.
    pub fn audio_source() -> Server {
        let uuid = |v| Element::Uuid(Uuid::from_u16(v));
        let sdp = Record::new(
            0x0000_0000,
            vec![
                (attribute::SERVICE_CLASS_ID_LIST, Element::Sequence(vec![uuid(service::SERVICE_DISCOVERY_SERVER)])),
                (attribute::VERSION_NUMBER_LIST, Element::Sequence(vec![Element::U16(0x0100)])),
            ],
        );
        let source = Record::new(
            0x0001_0001,
            vec![
                (attribute::SERVICE_CLASS_ID_LIST, Element::Sequence(vec![uuid(service::AUDIO_SOURCE)])),
                (
                    attribute::PROTOCOL_DESCRIPTOR_LIST,
                    Element::Sequence(vec![
                        Element::Sequence(vec![uuid(protocol::L2CAP), Element::U16(crate::avdtp::PSM)]),
                        Element::Sequence(vec![uuid(protocol::AVDTP), Element::U16(0x0103)]),
                    ]),
                ),
                (attribute::BROWSE_GROUP_LIST, Element::Sequence(vec![uuid(service::PUBLIC_BROWSE_ROOT)])),
                (
                    attribute::LANGUAGE_BASE_ATTRIBUTE_ID_LIST,
                    // English, in UTF-8 (its MIBenum, 106), from 0x0100.
                    Element::Sequence(vec![Element::U16(0x656E), Element::U16(106), Element::U16(0x0100)]),
                ),
                (
                    attribute::PROFILE_DESCRIPTOR_LIST,
                    Element::Sequence(vec![Element::Sequence(vec![
                        uuid(service::ADVANCED_AUDIO_DISTRIBUTION),
                        Element::U16(0x0104),
                    ])]),
                ),
                (attribute::SERVICE_NAME, Element::Text(b"Audio Source".to_vec())),
                (attribute::PROVIDER_NAME, Element::Text(b"Veda".to_vec())),
                // A player.
                (attribute::SUPPORTED_FEATURES, Element::U16(0x0001)),
            ],
        );
        Server::new(vec![sdp, source])
    }

    /// The answer to the request `request`, to fit an L2CAP SDU of `mtu`
    /// bytes. Every request is answered: one this server cannot serve with
    /// an error response.
    pub fn answer(&self, request: &[u8], mtu: usize) -> Vec<u8> {
        let transaction = request.get(1..3).map_or(0, |t| u16::from_be_bytes([t[0], t[1]]));
        let refuse = |code: u16| pdu(pdu::ERROR_RESPONSE, transaction, &code.to_be_bytes());
        let (id, _, params) = match split_pdu(request) {
            Ok(p) => p,
            Err(_) => return refuse(error::INVALID_PDU_SIZE),
        };
        // The room in a response for its parts: the PDU's header and the
        // longest continuation state this server sends.
        let room = mtu.saturating_sub(5 + 3).min(u16::MAX as usize);
        let result = match id {
            pdu::SERVICE_SEARCH_REQUEST => self.search(params, room),
            pdu::SERVICE_ATTRIBUTE_REQUEST => self.attribute(params, room),
            pdu::SERVICE_SEARCH_ATTRIBUTE_REQUEST => self.search_attribute(params, room),
            _ => Err(error::INVALID_SYNTAX),
        };
        match result {
            Ok(params) => pdu(id + 1, transaction, &params),
            Err(code) => refuse(code),
        }
    }

    /// ServiceSearchRequest: the handles of the records that match.
    fn search(&self, params: &[u8], room: usize) -> Result<Vec<u8>, u16> {
        let (pattern, at) = pattern(params)?;
        let max = params.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).ok_or(error::INVALID_SYNTAX)?;
        let offset = continuation(&params[at + 2..])?;
        let handles: Vec<u32> =
            self.records.iter().filter(|r| r.matches(&pattern)).map(|r| r.handle).take(max as usize).collect();
        // Each part: its counts (4 bytes), then as many handles as fit.
        let per_part = (room.saturating_sub(4) / 4).max(1);
        if offset > handles.len() {
            return Err(error::INVALID_CONTINUATION);
        }
        let part = &handles[offset..(offset + per_part).min(handles.len())];
        let mut out = Vec::new();
        out.extend_from_slice(&(handles.len() as u16).to_be_bytes());
        out.extend_from_slice(&(part.len() as u16).to_be_bytes());
        for h in part {
            out.extend_from_slice(&h.to_be_bytes());
        }
        push_continuation(&mut out, offset + part.len(), handles.len());
        Ok(out)
    }

    /// ServiceAttributeRequest: attributes of one record.
    fn attribute(&self, params: &[u8], room: usize) -> Result<Vec<u8>, u16> {
        let handle =
            params.get(..4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).ok_or(error::INVALID_SYNTAX)?;
        let (limit, ranges, at) = limits(&params[4..])?;
        let offset = continuation(&params[4 + at..])?;
        let record = self.records.iter().find(|r| r.handle == handle).ok_or(error::INVALID_RECORD_HANDLE)?;
        part(record.attributes(&ranges).to_vec(), offset, limit, room)
    }

    /// ServiceSearchAttributeRequest: attributes of every record that
    /// matches.
    fn search_attribute(&self, params: &[u8], room: usize) -> Result<Vec<u8>, u16> {
        let (pattern, at) = pattern(params)?;
        let (limit, ranges, n) = limits(&params[at..])?;
        let offset = continuation(&params[at + n..])?;
        let lists = self.records.iter().filter(|r| r.matches(&pattern)).map(|r| r.attributes(&ranges)).collect();
        part(Element::Sequence(lists).to_vec(), offset, limit, room)
    }
}

/// A request's service search pattern: its UUIDs, and the bytes it takes.
fn pattern(params: &[u8]) -> Result<(Vec<Uuid>, usize), u16> {
    let (e, n) = Element::parse(params).map_err(|_| error::INVALID_SYNTAX)?;
    let Element::Sequence(items) = e else { return Err(error::INVALID_SYNTAX) };
    if items.is_empty() || items.len() > MAX_PATTERN {
        return Err(error::INVALID_SYNTAX);
    }
    let uuids = items.iter().map(Element::as_uuid).collect::<Option<Vec<_>>>().ok_or(error::INVALID_SYNTAX)?;
    Ok((uuids, n))
}

/// A request's limit on attribute bytes, its attribute ids (ranges of
/// them), and the bytes they take.
type Limits = (usize, Vec<(u16, u16)>, usize);

fn limits(params: &[u8]) -> Result<Limits, u16> {
    let limit = params.get(..2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize).ok_or(error::INVALID_SYNTAX)?;
    if limit < MIN_ATTRIBUTE_BYTES {
        return Err(error::INVALID_SYNTAX);
    }
    let (e, n) = Element::parse(&params[2..]).map_err(|_| error::INVALID_SYNTAX)?;
    let Element::Sequence(items) = e else { return Err(error::INVALID_SYNTAX) };
    if items.is_empty() || items.len() > MAX_RANGES {
        return Err(error::INVALID_SYNTAX);
    }
    let mut ranges = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Element::U16(id) => ranges.push((id, id)),
            Element::U32(r) => ranges.push(((r >> 16) as u16, r as u16)),
            _ => return Err(error::INVALID_SYNTAX),
        }
    }
    Ok((limit, ranges, 2 + n))
}

/// Where a request's continuation state says the answer goes on (0 for
/// none); the state must end the request.
fn continuation(rest: &[u8]) -> Result<usize, u16> {
    match rest {
        [0] => Ok(0),
        [2, hi, lo] => Ok(u16::from_be_bytes([*hi, *lo]) as usize),
        _ => Err(error::INVALID_CONTINUATION),
    }
}

/// Ends a response with the continuation state for `next` of `total`
/// (none once all is sent).
fn push_continuation(out: &mut Vec<u8>, next: usize, total: usize) {
    if next < total {
        out.push(2);
        out.extend_from_slice(&(next as u16).to_be_bytes());
    } else {
        out.push(0);
    }
}

/// The part of `whole` (an attribute list, or lists) from `offset`, at
/// most `limit` bytes, with its length (which takes two bytes of `room` too)
/// and the continuation state.
fn part(whole: Vec<u8>, offset: usize, limit: usize, room: usize) -> Result<Vec<u8>, u16> {
    // A continuation past the end, or at it (nothing would be left).
    if offset > whole.len() || (offset == whole.len() && offset != 0) {
        return Err(error::INVALID_CONTINUATION);
    }
    let most = limit.min(room.saturating_sub(2)).max(1);
    let end = (offset + most).min(whole.len());
    let mut out = Vec::with_capacity(2 + end - offset + 3);
    out.extend_from_slice(&((end - offset) as u16).to_be_bytes());
    out.extend_from_slice(&whole[offset..end]);
    push_continuation(&mut out, end, whole.len());
    Ok(out)
}

#[cfg(test)]
mod tests {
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
}
