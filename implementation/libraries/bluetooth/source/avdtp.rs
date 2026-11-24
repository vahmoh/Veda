// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! AVDTP, the audio/video distribution transport protocol (AVDTP 1.3): the
//! signalling messages two devices exchange on an L2CAP channel to PSM 25
//! to find each other's stream endpoints, configure one, and open, start,
//! suspend and close its stream, whose media then go on a second channel to
//! the same PSM.
//!
//! This module is the wire: messages and their fragments, stream endpoint
//! descriptions and service capabilities. The procedures of an A2DP source
//! are `a2dp::Source`'s. Everything parsed comes from the other device:
//! lengths are checked, what is reassembled is bounded, and errors are
//! returned, never panics.

use alloc::vec::Vec;

/// The PSM of AVDTP's signalling and transport channels.
pub const PSM: u16 = 0x0019;

/// Signal identifiers.
pub mod signal {
    pub const DISCOVER: u8 = 0x01;
    pub const GET_CAPABILITIES: u8 = 0x02;
    pub const SET_CONFIGURATION: u8 = 0x03;
    pub const GET_CONFIGURATION: u8 = 0x04;
    pub const RECONFIGURE: u8 = 0x05;
    pub const OPEN: u8 = 0x06;
    pub const START: u8 = 0x07;
    pub const CLOSE: u8 = 0x08;
    pub const SUSPEND: u8 = 0x09;
    pub const ABORT: u8 = 0x0A;
    pub const SECURITY_CONTROL: u8 = 0x0B;
    pub const GET_ALL_CAPABILITIES: u8 = 0x0C;
    pub const DELAY_REPORT: u8 = 0x0D;
}

/// Service categories of capabilities.
pub mod category {
    pub const MEDIA_TRANSPORT: u8 = 0x01;
    pub const REPORTING: u8 = 0x02;
    pub const RECOVERY: u8 = 0x03;
    pub const CONTENT_PROTECTION: u8 = 0x04;
    pub const HEADER_COMPRESSION: u8 = 0x05;
    pub const MULTIPLEXING: u8 = 0x06;
    pub const MEDIA_CODEC: u8 = 0x07;
    pub const DELAY_REPORTING: u8 = 0x08;
}

/// Error codes of a rejection (AVDTP's; A2DP's own are `a2dp::error`).
pub mod error {
    pub const BAD_HEADER_FORMAT: u8 = 0x01;
    pub const BAD_LENGTH: u8 = 0x11;
    pub const BAD_ACP_SEID: u8 = 0x12;
    pub const SEP_IN_USE: u8 = 0x13;
    pub const SEP_NOT_IN_USE: u8 = 0x14;
    pub const BAD_SERV_CATEGORY: u8 = 0x17;
    pub const BAD_PAYLOAD_FORMAT: u8 = 0x18;
    pub const NOT_SUPPORTED_COMMAND: u8 = 0x19;
    pub const INVALID_CAPABILITIES: u8 = 0x1A;
    pub const BAD_MEDIA_TRANSPORT_FORMAT: u8 = 0x23;
    pub const BAD_STATE: u8 = 0x31;
}

/// Media types of stream endpoints and codecs.
pub mod media {
    pub const AUDIO: u8 = 0x00;
}

/// Media codec types for audio (the Bluetooth assigned numbers').
pub mod codec {
    pub const SBC: u8 = 0x00;
}

/// The most a reassembled message may be, and the packets it may take.
const MAX_MESSAGE: usize = 4096;
const MAX_PACKETS: u8 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageType {
    Command = 0,
    /// The signal is not known.
    GeneralReject = 1,
    Accept = 2,
    Reject = 3,
}

/// A signalling message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The transaction label (4 bits): a response has its command's.
    pub label: u8,
    pub kind: MessageType,
    pub signal: u8,
    pub payload: Vec<u8>,
}

impl Message {
    pub fn command(label: u8, signal: u8, payload: Vec<u8>) -> Message {
        Message { label, kind: MessageType::Command, signal, payload }
    }

    /// As a single packet: Veda's messages are small, far below the
    /// signalling channel's least MTU (48 bytes) but for its capabilities,
    /// which stay below it too.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(2 + self.payload.len());
        out.push((self.label & 0x0F) << 4 | self.kind as u8);
        out.push(self.signal & 0x3F);
        out.extend_from_slice(&self.payload);
        out
    }
}

/// Why a signalling packet was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvdtpError {
    /// Shorter than its header.
    Truncated,
    /// A continuation without a start, or one that does not follow it.
    Unexpected,
    /// A message larger, or of more packets, than accepted.
    TooLarge,
}

/// Puts messages sent as several packets (start, continue, end) back
/// together.
#[derive(Default)]
pub struct Reassembler {
    partial: Option<Partial>,
}

struct Partial {
    label: u8,
    kind: MessageType,
    signal: u8,
    expected: u8,
    received: u8,
    payload: Vec<u8>,
}

impl Reassembler {
    /// Takes a packet: the message it completes, if any.
    pub fn push(&mut self, packet: &[u8]) -> Result<Option<Message>, AvdtpError> {
        let &first = packet.first().ok_or(AvdtpError::Truncated)?;
        let label = first >> 4;
        let kind = match first & 3 {
            0 => MessageType::Command,
            1 => MessageType::GeneralReject,
            2 => MessageType::Accept,
            _ => MessageType::Reject,
        };
        match (first >> 2) & 3 {
            // A single packet ends any message cut short before it.
            0 => {
                self.partial = None;
                let &signal = packet.get(1).ok_or(AvdtpError::Truncated)?;
                Ok(Some(Message { label, kind, signal: signal & 0x3F, payload: packet[2..].to_vec() }))
            }
            1 => {
                let (&expected, &signal) =
                    (packet.get(1).ok_or(AvdtpError::Truncated)?, packet.get(2).ok_or(AvdtpError::Truncated)?);
                if !(2..=MAX_PACKETS).contains(&expected) {
                    self.partial = None;
                    return Err(AvdtpError::TooLarge);
                }
                self.partial = Some(Partial {
                    label,
                    kind,
                    signal: signal & 0x3F,
                    expected,
                    received: 1,
                    payload: packet[3..].to_vec(),
                });
                Ok(None)
            }
            end => {
                let Some(p) = self.partial.as_mut().filter(|p| p.label == label && p.kind == kind) else {
                    self.partial = None;
                    return Err(AvdtpError::Unexpected);
                };
                p.received += 1;
                if p.payload.len() + packet.len() - 1 > MAX_MESSAGE || p.received > p.expected {
                    self.partial = None;
                    return Err(AvdtpError::TooLarge);
                }
                p.payload.extend_from_slice(&packet[1..]);
                if end == 2 {
                    return Ok(None);
                }
                let p = self.partial.take().expect("a message being reassembled");
                if p.received != p.expected {
                    return Err(AvdtpError::Unexpected);
                }
                Ok(Some(Message { label: p.label, kind: p.kind, signal: p.signal, payload: p.payload }))
            }
        }
    }
}

/// A stream endpoint, as a discovery lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    /// Its identifier, 1 to 62.
    pub seid: u8,
    /// Another device uses it.
    pub in_use: bool,
    pub media: u8,
    /// A sink (else a source).
    pub sink: bool,
}

impl Endpoint {
    pub fn encode(&self) -> [u8; 2] {
        [(self.seid & 0x3F) << 2 | (self.in_use as u8) << 1, (self.media & 0x0F) << 4 | (self.sink as u8) << 3]
    }

    /// The endpoints of a discovery's answer.
    pub fn parse_list(payload: &[u8]) -> Result<Vec<Endpoint>, AvdtpError> {
        let (pairs, rest) = payload.as_chunks::<2>();
        if pairs.is_empty() || !rest.is_empty() {
            return Err(AvdtpError::Truncated);
        }
        Ok(pairs
            .iter()
            .map(|c| Endpoint { seid: c[0] >> 2, in_use: c[0] & 2 != 0, media: c[1] >> 4, sink: c[1] & 8 != 0 })
            .filter(|e| (1..=0x3E).contains(&e.seid))
            .collect())
    }
}

/// A service capability: its category and what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capability {
    pub category: u8,
    pub info: Vec<u8>,
}

impl Capability {
    pub fn media_transport() -> Capability {
        Capability { category: category::MEDIA_TRANSPORT, info: Vec::new() }
    }

    pub fn delay_reporting() -> Capability {
        Capability { category: category::DELAY_REPORTING, info: Vec::new() }
    }

    /// The media codec capability of `codec_type` for audio, with the
    /// codec's own information.
    pub fn audio_codec(codec_type: u8, codec_info: &[u8]) -> Capability {
        let mut info = Vec::with_capacity(2 + codec_info.len());
        info.push(media::AUDIO << 4);
        info.push(codec_type);
        info.extend_from_slice(codec_info);
        Capability { category: category::MEDIA_CODEC, info }
    }

    /// For a media codec capability: its media type, codec type and the
    /// codec's information.
    pub fn codec(&self) -> Option<(u8, u8, &[u8])> {
        (self.category == category::MEDIA_CODEC && self.info.len() >= 2)
            .then(|| (self.info[0] >> 4, self.info[1], &self.info[2..]))
    }

    pub fn encode_list(capabilities: &[Capability]) -> Vec<u8> {
        let mut out = Vec::new();
        for c in capabilities {
            out.push(c.category);
            out.push(c.info.len() as u8);
            out.extend_from_slice(&c.info);
        }
        out
    }

    /// The capabilities of `payload`. A malformed one fails the list with
    /// its category and the error code to reject it with.
    pub fn parse_list(mut payload: &[u8]) -> Result<Vec<Capability>, (u8, u8)> {
        let mut out = Vec::new();
        while !payload.is_empty() {
            let (&cat, rest) = payload.split_first().expect("not empty");
            let (&len, rest) = rest.split_first().ok_or((cat, error::BAD_LENGTH))?;
            let info = rest.get(..len as usize).ok_or((cat, error::BAD_LENGTH))?;
            payload = &rest[len as usize..];
            match cat {
                category::MEDIA_TRANSPORT if len != 0 => return Err((cat, error::BAD_MEDIA_TRANSPORT_FORMAT)),
                category::REPORTING | category::DELAY_REPORTING if len != 0 => {
                    return Err((cat, error::BAD_PAYLOAD_FORMAT));
                }
                category::MEDIA_CODEC if len < 2 => return Err((cat, error::BAD_PAYLOAD_FORMAT)),
                category::MEDIA_TRANSPORT..=category::DELAY_REPORTING => {}
                _ => return Err((cat, error::BAD_SERV_CATEGORY)),
            }
            if out.iter().any(|c: &Capability| c.category == cat) {
                return Err((cat, error::BAD_PAYLOAD_FORMAT));
            }
            out.push(Capability { category: cat, info: info.to_vec() });
        }
        Ok(out)
    }
}

/// The capability of `category` in `list`.
pub fn find(list: &[Capability], category: u8) -> Option<&Capability> {
    list.iter().find(|c| c.category == category)
}

#[cfg(test)]
mod tests {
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
        assert_eq!(
            find(&parsed, category::MEDIA_CODEC).and_then(|c| c.codec()),
            Some((0, 0, &[0xFF, 0xFF, 2, 53][..]))
        );
        // A media transport that says something, an unknown category, a
        // length beyond the payload, a category twice.
        assert_eq!(Capability::parse_list(&[1, 1, 0]), Err((1, error::BAD_MEDIA_TRANSPORT_FORMAT)));
        assert_eq!(Capability::parse_list(&[0x20, 0]), Err((0x20, error::BAD_SERV_CATEGORY)));
        assert_eq!(Capability::parse_list(&[7, 6, 0, 0]), Err((7, error::BAD_LENGTH)));
        assert_eq!(Capability::parse_list(&[1, 0, 1, 0]), Err((1, error::BAD_PAYLOAD_FORMAT)));
    }
}
