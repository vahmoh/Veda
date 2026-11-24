// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! SDP, the service discovery protocol (Core, Vol 3, Part B): devices ask
//! each other which services they offer, and with which protocols and
//! versions. [`Server`] answers for this computer (its audio source);
//! [`Search`] asks a device (whether it is an audio sink, and which AVDTP it
//! speaks).
//!
//! A service record is a list of attributes, each a 16-bit id and a data
//! element ([`Element`]): numbers, UUIDs, text, and sequences of them.
//! Everything a device sends is untrusted: parsing is bounded in depth,
//! count and length, and fails with an [`SdpError`] rather than panics.

mod client;
mod server;

use alloc::vec::Vec;

pub use client::{Search, ServiceRecord};
pub use server::{Record, Server};

use crate::uuid::Uuid;

/// The PSM of SDP's channels, which devices reach before they pair.
pub const PSM: u16 = 0x0001;

/// PDU identifiers.
pub mod pdu {
    pub const ERROR_RESPONSE: u8 = 0x01;
    pub const SERVICE_SEARCH_REQUEST: u8 = 0x02;
    pub const SERVICE_SEARCH_RESPONSE: u8 = 0x03;
    pub const SERVICE_ATTRIBUTE_REQUEST: u8 = 0x04;
    pub const SERVICE_ATTRIBUTE_RESPONSE: u8 = 0x05;
    pub const SERVICE_SEARCH_ATTRIBUTE_REQUEST: u8 = 0x06;
    pub const SERVICE_SEARCH_ATTRIBUTE_RESPONSE: u8 = 0x07;
}

/// Error codes of an error response.
pub mod error {
    pub const INVALID_VERSION: u16 = 0x0001;
    pub const INVALID_RECORD_HANDLE: u16 = 0x0002;
    pub const INVALID_SYNTAX: u16 = 0x0003;
    pub const INVALID_PDU_SIZE: u16 = 0x0004;
    pub const INVALID_CONTINUATION: u16 = 0x0005;
    pub const INSUFFICIENT_RESOURCES: u16 = 0x0006;
}

/// Attribute ids, universal and A2DP's.
pub mod attribute {
    pub const SERVICE_RECORD_HANDLE: u16 = 0x0000;
    pub const SERVICE_CLASS_ID_LIST: u16 = 0x0001;
    pub const PROTOCOL_DESCRIPTOR_LIST: u16 = 0x0004;
    pub const BROWSE_GROUP_LIST: u16 = 0x0005;
    pub const LANGUAGE_BASE_ATTRIBUTE_ID_LIST: u16 = 0x0006;
    pub const PROFILE_DESCRIPTOR_LIST: u16 = 0x0009;
    /// The service's name, at the primary language's base (0x0100).
    pub const SERVICE_NAME: u16 = 0x0100;
    pub const PROVIDER_NAME: u16 = 0x0102;
    /// The SDP server's record: the SDP versions it speaks.
    pub const VERSION_NUMBER_LIST: u16 = 0x0200;
    /// A2DP's supported features (and others' at the same id).
    pub const SUPPORTED_FEATURES: u16 = 0x0311;
}

/// Why SDP data could not be read or a request served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SdpError {
    /// The data ends inside an element or a PDU.
    Truncated,
    /// An element or PDU is not what SDP allows there.
    Malformed,
    /// Deeper, longer or more than this side accepts.
    TooLarge,
    /// The device answered with an error response (its code).
    Refused(u16),
    /// An answer to another question (its transaction id, or its kind).
    Unexpected,
}

impl core::fmt::Display for SdpError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            SdpError::Truncated => f.write_str("the SDP data is cut short"),
            SdpError::Malformed => f.write_str("the SDP data is malformed"),
            SdpError::TooLarge => f.write_str("the SDP data is larger than accepted"),
            SdpError::Refused(code) => write!(f, "the device refused the SDP request (error {code:#06x})"),
            SdpError::Unexpected => f.write_str("the SDP answer is not to the question asked"),
        }
    }
}

/// How deep sequences may nest, and how many elements one parse reads.
const MAX_DEPTH: u8 = 8;
const MAX_ELEMENTS: usize = 4096;

/// A data element (Part B, 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Element {
    Nil,
    U8(u8),
    U16(u16),
    U32(u32),
    U64(u64),
    I8(i8),
    I16(i16),
    I32(i32),
    I64(i64),
    Uuid(Uuid),
    /// Text, as sent (most are UTF-8).
    Text(Vec<u8>),
    Bool(bool),
    Sequence(Vec<Element>),
    Alternative(Vec<Element>),
    Url(Vec<u8>),
    /// What Veda does not read (128-bit numbers, reserved types), skipped.
    Other,
}

impl Element {
    /// The element at the start of `data`, and its length.
    pub fn parse(data: &[u8]) -> Result<(Element, usize), SdpError> {
        let mut budget = MAX_ELEMENTS;
        parse_at(data, 0, &mut budget)
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        let header = |kind: u8, size: u8| (kind << 3) | size;
        match self {
            Element::Nil => out.push(0),
            Element::U8(v) => out.extend_from_slice(&[header(1, 0), *v]),
            Element::U16(v) => {
                out.push(header(1, 1));
                out.extend_from_slice(&v.to_be_bytes());
            }
            Element::U32(v) => {
                out.push(header(1, 2));
                out.extend_from_slice(&v.to_be_bytes());
            }
            Element::U64(v) => {
                out.push(header(1, 3));
                out.extend_from_slice(&v.to_be_bytes());
            }
            Element::I8(v) => out.extend_from_slice(&[header(2, 0), *v as u8]),
            Element::I16(v) => {
                out.push(header(2, 1));
                out.extend_from_slice(&v.to_be_bytes());
            }
            Element::I32(v) => {
                out.push(header(2, 2));
                out.extend_from_slice(&v.to_be_bytes());
            }
            Element::I64(v) => {
                out.push(header(2, 3));
                out.extend_from_slice(&v.to_be_bytes());
            }
            Element::Uuid(u) => match u.as_u16() {
                Some(short) => {
                    out.push(header(3, 1));
                    out.extend_from_slice(&short.to_be_bytes());
                }
                None => {
                    out.push(header(3, 4));
                    out.extend_from_slice(&u.0);
                }
            },
            Element::Text(t) => encode_bytes(out, 4, t),
            Element::Bool(b) => out.extend_from_slice(&[header(5, 0), *b as u8]),
            Element::Sequence(items) | Element::Alternative(items) => {
                let kind = if matches!(self, Element::Sequence(_)) { 6 } else { 7 };
                let mut body = Vec::new();
                for item in items {
                    item.encode(&mut body);
                }
                encode_bytes(out, kind, &body);
            }
            Element::Url(u) => encode_bytes(out, 8, u),
            // Never encoded: it is only what parsing skipped.
            Element::Other => out.push(0),
        }
    }

    pub fn to_vec(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.encode(&mut out);
        out
    }

    pub fn as_u16(&self) -> Option<u16> {
        match *self {
            Element::U8(v) => Some(v as u16),
            Element::U16(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_u32(&self) -> Option<u32> {
        match *self {
            Element::U8(v) => Some(v as u32),
            Element::U16(v) => Some(v as u32),
            Element::U32(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_uuid(&self) -> Option<Uuid> {
        match self {
            Element::Uuid(u) => Some(*u),
            _ => None,
        }
    }

    /// The items of a sequence or an alternative (none for another
    /// element).
    pub fn items(&self) -> &[Element] {
        match self {
            Element::Sequence(items) | Element::Alternative(items) => items,
            _ => &[],
        }
    }

    /// Every UUID in the element, however deep.
    pub fn uuids(&self, out: &mut Vec<Uuid>) {
        match self {
            Element::Uuid(u) => out.push(*u),
            Element::Sequence(items) | Element::Alternative(items) => items.iter().for_each(|i| i.uuids(out)),
            _ => {}
        }
    }
}

/// Text, a sequence or a URL: its type, the length's size and the bytes.
fn encode_bytes(out: &mut Vec<u8>, kind: u8, bytes: &[u8]) {
    let len = bytes.len();
    if len <= u8::MAX as usize {
        out.extend_from_slice(&[(kind << 3) | 5, len as u8]);
    } else if len <= u16::MAX as usize {
        out.push((kind << 3) | 6);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push((kind << 3) | 7);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
    out.extend_from_slice(bytes);
}

fn parse_at(data: &[u8], depth: u8, budget: &mut usize) -> Result<(Element, usize), SdpError> {
    if *budget == 0 || depth > MAX_DEPTH {
        return Err(SdpError::TooLarge);
    }
    *budget -= 1;
    let &h = data.first().ok_or(SdpError::Truncated)?;
    let (kind, size) = (h >> 3, h & 7);
    // The data's length, and where it starts.
    let (len, start): (usize, usize) = match size {
        0 if kind == 0 => (0, 1),
        0..=4 => (1usize << size, 1),
        5 => (*data.get(1).ok_or(SdpError::Truncated)? as usize, 2),
        6 => (
            u16::from_be_bytes([*data.get(1).ok_or(SdpError::Truncated)?, *data.get(2).ok_or(SdpError::Truncated)?])
                as usize,
            3,
        ),
        _ => {
            let b = data.get(1..5).ok_or(SdpError::Truncated)?;
            (u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize, 5)
        }
    };
    let end = start.checked_add(len).ok_or(SdpError::TooLarge)?;
    let body = data.get(start..end).ok_or(SdpError::Truncated)?;
    let be = |n: usize| body.iter().take(n).fold(0u64, |v, &b| v << 8 | b as u64);
    let element = match (kind, size) {
        (0, 0) => Element::Nil,
        (1, 0) => Element::U8(body[0]),
        (1, 1) => Element::U16(be(2) as u16),
        (1, 2) => Element::U32(be(4) as u32),
        (1, 3) => Element::U64(be(8)),
        (2, 0) => Element::I8(body[0] as i8),
        (2, 1) => Element::I16(be(2) as u16 as i16),
        (2, 2) => Element::I32(be(4) as u32 as i32),
        (2, 3) => Element::I64(be(8) as i64),
        (1 | 2, 4) => Element::Other,
        (3, 1 | 2 | 4) => Element::Uuid(Uuid::from_be(body).ok_or(SdpError::Malformed)?),
        (4, 5..=7) => Element::Text(body.to_vec()),
        (5, 0) => Element::Bool(body[0] != 0),
        (6 | 7, 5..=7) => {
            let mut items = Vec::new();
            let mut at = 0;
            while at < body.len() {
                let (item, n) = parse_at(&body[at..], depth + 1, budget)?;
                items.push(item);
                at += n;
            }
            if kind == 6 { Element::Sequence(items) } else { Element::Alternative(items) }
        }
        (8, 5..=7) => Element::Url(body.to_vec()),
        // Reserved types (9 to 31) are skipped by their length.
        (9.., _) => Element::Other,
        _ => return Err(SdpError::Malformed),
    };
    Ok((element, end))
}

/// A PDU's header and parameters.
pub(crate) fn pdu(id: u8, transaction: u16, params: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + params.len());
    out.push(id);
    out.extend_from_slice(&transaction.to_be_bytes());
    out.extend_from_slice(&(params.len() as u16).to_be_bytes());
    out.extend_from_slice(params);
    out
}

/// Splits a PDU into its id, transaction id and parameters, checking that
/// its length is what its header says.
pub(crate) fn split_pdu(data: &[u8]) -> Result<(u8, u16, &[u8]), SdpError> {
    if data.len() < 5 {
        return Err(SdpError::Truncated);
    }
    let len = u16::from_be_bytes([data[3], data[4]]) as usize;
    if data.len() != 5 + len {
        return Err(SdpError::Malformed);
    }
    Ok((data[0], u16::from_be_bytes([data[1], data[2]]), &data[5..]))
}

#[cfg(test)]
mod tests {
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
}
