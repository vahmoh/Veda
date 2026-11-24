// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Extended inquiry responses (Core, Vol 3, Part C, 8; the Core
//! Specification Supplement's data types): what a device says of itself as
//! it is found, a list of length, type and data, of which Veda reads the
//! name, the class of device, the services and the appearance.
//!
//! Every byte comes from whoever answered an inquiry: parsing never fails
//! (it stops at what does not fit), the name is cleaned for showing, and
//! what is kept is bounded.

use alloc::string::String;
use alloc::vec::Vec;

use crate::class::Class;
use crate::uuid::Uuid;

/// The most service UUIDs kept of one response.
pub const MAX_UUIDS: usize = 32;
/// The longest name kept, in bytes (HCI's limit).
pub const MAX_NAME: usize = 248;

/// What an extended inquiry response says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Eir {
    /// The name, cleaned; `complete` false for a shortened one.
    pub name: Option<String>,
    pub name_complete: bool,
    pub class: Option<Class>,
    pub uuids: Vec<Uuid>,
    pub appearance: Option<u16>,
    pub tx_power: Option<i8>,
}

const UUID16_SOME: u8 = 0x02;
const UUID16_ALL: u8 = 0x03;
const UUID32_SOME: u8 = 0x04;
const UUID32_ALL: u8 = 0x05;
const UUID128_SOME: u8 = 0x06;
const UUID128_ALL: u8 = 0x07;
const NAME_SHORT: u8 = 0x08;
const NAME_COMPLETE: u8 = 0x09;
const TX_POWER: u8 = 0x0A;
const CLASS_OF_DEVICE: u8 = 0x0D;
const APPEARANCE: u8 = 0x19;

impl Eir {
    pub fn parse(mut data: &[u8]) -> Eir {
        let mut eir = Eir::default();
        while let Some((&len, rest)) = data.split_first() {
            // A length of 0 ends the significant part.
            let len = len as usize;
            if len == 0 || rest.len() < len {
                break;
            }
            let (field, next) = rest.split_at(len);
            data = next;
            let (kind, value) = (field[0], &field[1..]);
            match kind {
                UUID16_SOME | UUID16_ALL => eir.add_uuids(value, 2),
                UUID32_SOME | UUID32_ALL => eir.add_uuids(value, 4),
                UUID128_SOME | UUID128_ALL => eir.add_uuids(value, 16),
                NAME_COMPLETE => {
                    eir.name = clean_name(value);
                    eir.name_complete = eir.name.is_some();
                }
                // A shortened name only stands in for a complete one.
                NAME_SHORT if !eir.name_complete => eir.name = clean_name(value),
                TX_POWER if value.len() == 1 => eir.tx_power = Some(value[0] as i8),
                CLASS_OF_DEVICE if value.len() == 3 => eir.class = Some(Class::from_le([value[0], value[1], value[2]])),
                APPEARANCE if value.len() == 2 => eir.appearance = Some(u16::from_le_bytes([value[0], value[1]])),
                // The flags (0x01), manufacturers' data and the rest.
                _ => {}
            }
        }
        eir
    }

    fn add_uuids(&mut self, value: &[u8], size: usize) {
        for chunk in value.chunks_exact(size) {
            if self.uuids.len() >= MAX_UUIDS {
                return;
            }
            if let Some(u) = Uuid::from_le(chunk)
                && !self.uuids.contains(&u)
            {
                self.uuids.push(u);
            }
        }
    }

    /// Whether the device lists the SIG's service `uuid16`.
    pub fn lists(&self, uuid16: u16) -> bool {
        self.uuids.iter().any(|u| u.as_u16() == Some(uuid16))
    }
}

/// A device's name as people may be shown it: UTF-8 (anything else
/// replaced), up to the first NUL (names come padded), without control
/// characters or the spaces around it, and at most [`MAX_NAME`] bytes.
/// `None` if nothing is left.
pub fn clean_name(raw: &[u8]) -> Option<String> {
    let raw = raw.split(|&b| b == 0).next().unwrap_or(&[]);
    let raw = &raw[..raw.len().min(MAX_NAME)];
    let text = String::from_utf8_lossy(raw);
    let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| String::from(trimmed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uuid::service;
    use alloc::vec;

    #[test]
    fn responses_say_names_classes_and_services() {
        let data = [
            // Flags.
            2, 0x01, 0x06, //
            // A shortened name, then the complete one.
            4, 0x08, b'W', b'H', b'-', //
            11, 0x09, b'W', b'H', b'-', b'1', b'0', b'0', b'0', b'X', b'M', b'4', //
            // Audio sink and handsfree, as 16-bit UUIDs.
            5, 0x03, 0x0B, 0x11, 0x1E, 0x11, //
            // Class: headphones.
            4, 0x0D, 0x04, 0x04, 0x24, //
            2, 0x0A, 0xF8, //
            // Padding.
            0, 0, 0,
        ];
        let eir = Eir::parse(&data);
        assert_eq!(eir.name.as_deref(), Some("WH-1000XM4"));
        assert!(eir.name_complete);
        assert!(eir.lists(service::AUDIO_SINK) && eir.lists(service::HANDSFREE));
        assert_eq!(eir.class, Some(Class(0x240404)));
        assert_eq!(eir.tx_power, Some(-8));
    }

    #[test]
    fn damaged_responses_give_what_they_can() {
        // A field running past the end: the fields before it stay.
        let eir = Eir::parse(&[5, 0x09, b'B', b'o', b's', b'e', 9, 0x03, 0x0B]);
        assert_eq!(eir.name.as_deref(), Some("Bose"));
        assert!(eir.uuids.is_empty());
        // A class of the wrong size is not a class.
        assert_eq!(Eir::parse(&[3, 0x0D, 1, 2]).class, None);
        // UUIDs beyond the bound are dropped, repeats kept once.
        let mut many = vec![0x41u8, 0x03];
        for i in 0..32u16 {
            many.extend_from_slice(&(0x1100 + i).to_le_bytes());
        }
        many.extend_from_slice(&[0x00, 0x11]);
        many[0] = (many.len() - 1) as u8;
        let eir = Eir::parse(&many);
        assert_eq!(eir.uuids.len(), MAX_UUIDS);
        assert!(Eir::parse(&[]).name.is_none());
    }

    #[test]
    fn names_are_cleaned_for_showing() {
        assert_eq!(clean_name(b"  Car\x07 kit \0\0garbage").as_deref(), Some("Car kit"));
        assert_eq!(clean_name(b"Caf\xc3\xa9 \xff").as_deref(), Some("Café \u{fffd}"));
        assert_eq!(clean_name(b"\0name"), None);
        assert_eq!(clean_name(b"   "), None);
        assert_eq!(clean_name(&[b'a'; 300]).map(|n| n.len()), Some(MAX_NAME));
    }
}
