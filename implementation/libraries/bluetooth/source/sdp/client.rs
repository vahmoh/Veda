// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The SDP client: one ServiceSearchAttributeRequest, followed through its
//! continuations, and the records it returns, read for what Veda needs of
//! them (service classes, protocol and profile versions, features).

use alloc::vec::Vec;

use super::{Element, SdpError, attribute, pdu, split_pdu};
use crate::uuid::Uuid;

/// The most an answer may total, across its parts, and how many parts it
/// may take.
const MAX_ANSWER: usize = 32 * 1024;
const MAX_PARTS: usize = 64;

/// A search for the records with `pattern`'s UUIDs, and the attributes of
/// `ranges`.
pub struct Search {
    pattern: Vec<Uuid>,
    ranges: Vec<(u16, u16)>,
    transaction: u16,
    /// The attribute bytes each part may carry.
    limit: u16,
    /// What came so far, and the state to go on from.
    collected: Vec<u8>,
    continuation: Vec<u8>,
    parts: usize,
}

impl Search {
    pub fn new(pattern: &[Uuid], ranges: &[(u16, u16)]) -> Search {
        Search {
            pattern: pattern.to_vec(),
            ranges: ranges.to_vec(),
            transaction: 0,
            limit: 0xFFFF,
            collected: Vec::new(),
            continuation: Vec::new(),
            parts: 0,
        }
    }

    /// The attribute bytes each part of the answer may carry (at least 7).
    pub fn set_limit(&mut self, limit: u16) {
        self.limit = limit.max(7);
    }

    /// The next request: the first, or the one that asks for the next part.
    pub fn request(&mut self) -> Vec<u8> {
        self.transaction = self.transaction.wrapping_add(1);
        let pattern = Element::Sequence(self.pattern.iter().map(|u| Element::Uuid(*u)).collect());
        let ids = Element::Sequence(
            self.ranges
                .iter()
                .map(|&(lo, hi)| if lo == hi { Element::U16(lo) } else { Element::U32((lo as u32) << 16 | hi as u32) })
                .collect(),
        );
        let mut params = pattern.to_vec();
        params.extend_from_slice(&self.limit.to_be_bytes());
        ids.encode(&mut params);
        params.push(self.continuation.len() as u8);
        params.extend_from_slice(&self.continuation);
        super::pdu(pdu::SERVICE_SEARCH_ATTRIBUTE_REQUEST, self.transaction, &params)
    }

    /// Takes an answer to the latest [`request`](Self::request): the records
    /// once the answer is whole, `None` while a part is still to be asked
    /// for (with another request).
    pub fn response(&mut self, answer: &[u8]) -> Result<Option<Vec<ServiceRecord>>, SdpError> {
        let (id, transaction, params) = split_pdu(answer)?;
        if transaction != self.transaction {
            return Err(SdpError::Unexpected);
        }
        if id == pdu::ERROR_RESPONSE {
            let code = params.get(..2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
            return Err(SdpError::Refused(code));
        }
        if id != pdu::SERVICE_SEARCH_ATTRIBUTE_RESPONSE {
            return Err(SdpError::Unexpected);
        }
        let count = params.get(..2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize).ok_or(SdpError::Truncated)?;
        let lists = params.get(2..2 + count).ok_or(SdpError::Truncated)?;
        let state = &params[2 + count..];
        let (&state_len, state) = state.split_first().ok_or(SdpError::Truncated)?;
        if state_len as usize != state.len() || state.len() > 16 {
            return Err(SdpError::Malformed);
        }
        self.parts += 1;
        if self.collected.len() + lists.len() > MAX_ANSWER || self.parts > MAX_PARTS {
            return Err(SdpError::TooLarge);
        }
        self.collected.extend_from_slice(lists);
        if !state.is_empty() {
            self.continuation = state.to_vec();
            return Ok(None);
        }
        let (whole, n) = Element::parse(&self.collected)?;
        if n != self.collected.len() {
            return Err(SdpError::Malformed);
        }
        let Element::Sequence(records) = whole else { return Err(SdpError::Malformed) };
        records.into_iter().map(ServiceRecord::from_element).collect::<Result<Vec<_>, _>>().map(Some)
    }
}

/// A device's service record, as a search returned it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceRecord {
    attributes: Vec<(u16, Element)>,
}

impl ServiceRecord {
    /// A record from its attribute list: ids and values, in pairs.
    fn from_element(e: Element) -> Result<ServiceRecord, SdpError> {
        let Element::Sequence(items) = e else { return Err(SdpError::Malformed) };
        if items.len() % 2 != 0 {
            return Err(SdpError::Malformed);
        }
        let mut attributes = Vec::with_capacity(items.len() / 2);
        let mut items = items.into_iter();
        while let (Some(id), Some(value)) = (items.next(), items.next()) {
            let Element::U16(id) = id else { return Err(SdpError::Malformed) };
            attributes.push((id, value));
        }
        Ok(ServiceRecord { attributes })
    }

    pub fn get(&self, id: u16) -> Option<&Element> {
        self.attributes.iter().find(|(i, _)| *i == id).map(|(_, v)| v)
    }

    /// The service classes the record is of.
    pub fn classes(&self) -> Vec<Uuid> {
        self.get(attribute::SERVICE_CLASS_ID_LIST)
            .map(|e| e.items().iter().filter_map(Element::as_uuid).collect())
            .unwrap_or_default()
    }

    /// The protocol `uuid16`'s entry in the protocol descriptor list: its
    /// first parameter (a PSM for L2CAP, a version for AVDTP).
    pub fn protocol_parameter(&self, uuid16: u16) -> Option<u16> {
        self.get(attribute::PROTOCOL_DESCRIPTOR_LIST)?
            .items()
            .iter()
            .find(|p| p.items().first().and_then(Element::as_uuid).and_then(|u| u.as_u16()) == Some(uuid16))?
            .items()
            .get(1)?
            .as_u16()
    }

    /// The version of the protocol `uuid16` the record names.
    pub fn protocol_version(&self, uuid16: u16) -> Option<u16> {
        self.protocol_parameter(uuid16)
    }

    /// The version of the profile `uuid16` the record names.
    pub fn profile_version(&self, uuid16: u16) -> Option<u16> {
        self.get(attribute::PROFILE_DESCRIPTOR_LIST)?
            .items()
            .iter()
            .find(|p| p.items().first().and_then(Element::as_uuid).and_then(|u| u.as_u16()) == Some(uuid16))?
            .items()
            .get(1)?
            .as_u16()
    }

    pub fn features(&self) -> Option<u16> {
        self.get(attribute::SUPPORTED_FEATURES)?.as_u16()
    }
}

#[cfg(test)]
mod tests {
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
}
