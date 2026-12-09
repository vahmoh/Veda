// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! GUIDs, as partition tables and UEFI keep them: sixteen bytes whose
//! first three fields are little-endian, written as text with those fields
//! the other way round (`c12a7328-f81f-11d2-ba4b-00a0c93ec93b`).

use core::fmt;

/// A GUID, in the bytes a partition table holds.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Guid(pub [u8; 16]);

impl Guid {
    /// The GUID no partition has: an unused entry's type.
    pub const ZERO: Guid = Guid([0; 16]);

    /// The GUID written `aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee`: `a`, `b`
    /// and `c` its first three fields, `d` its last eight bytes.
    pub const fn new(a: u32, b: u16, c: u16, d: [u8; 8]) -> Guid {
        let (a, b, c) = (a.to_le_bytes(), b.to_le_bytes(), c.to_le_bytes());
        Guid([a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
    }

    /// A new GUID of `random` bytes (version 4 of RFC 9562, as its text
    /// then says): the caller's bytes are from a random generator fit for
    /// keys, so that no two disks or partitions share one.
    pub fn random(random: [u8; 16]) -> Guid {
        let mut g = random;
        // The version is the high four bits of the third field, which is
        // little-endian here; the variant the high two of the ninth byte.
        g[7] = g[7] & 0x0F | 0x40;
        g[8] = g[8] & 0x3F | 0x80;
        Guid(g)
    }

    pub fn is_zero(&self) -> bool {
        self.0 == [0; 16]
    }

    /// The GUID that `text` writes, in either case; `None` if it is not
    /// one.
    pub fn parse(text: &str) -> Option<Guid> {
        let t = text.as_bytes();
        if t.len() != 36 || [8, 13, 18, 23].iter().any(|&i| t[i] != b'-') {
            return None;
        }
        let mut digits = t.iter().filter(|&&c| c != b'-').map(|&c| (c as char).to_digit(16));
        let mut bytes = [0u8; 16];
        for b in &mut bytes {
            let (high, low) = (digits.next()??, digits.next()??);
            *b = (high << 4 | low) as u8;
        }
        if digits.next().is_some() {
            return None;
        }
        // As written, the first three fields are the other way round.
        bytes[..4].reverse();
        bytes[4..6].reverse();
        bytes[6..8].reverse();
        Some(Guid(bytes))
    }
}

impl fmt::Display for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let b = &self.0;
        write!(
            f,
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
        )
    }
}

impl fmt::Debug for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::ToString;

    /// The EFI system partition's type, as the specification writes it and
    /// as a partition table holds it.
    const ESP_TEXT: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
    const ESP_BYTES: [u8; 16] =
        [0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11, 0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B];

    #[test]
    fn a_guid_is_written_with_its_first_fields_reversed() {
        let esp = Guid::new(0xC12A7328, 0xF81F, 0x11D2, [0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B]);
        assert_eq!(esp.0, ESP_BYTES);
        assert_eq!(esp.to_string(), ESP_TEXT);
        assert_eq!(Guid::parse(ESP_TEXT), Some(esp));
        assert_eq!(Guid::parse(&ESP_TEXT.to_uppercase()), Some(esp));
    }

    #[test]
    fn text_that_is_no_guid_is_refused() {
        for text in [
            "",
            "c12a7328-f81f-11d2-ba4b-00a0c93ec93",
            "c12a7328-f81f-11d2-ba4b-00a0c93ec93b0",
            "c12a7328f81f-11d2-ba4b-00a0c93ec93b-",
            "c12a7328-f81f-11d2-ba4b-00a0c93ec93g",
            "c12a7328-f81f-11d2-ba4b+00a0c93ec93b",
            "+12a7328-f81f-11d2-ba4b-00a0c93ec93b",
        ] {
            assert_eq!(Guid::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_random_guid_says_that_it_is_one() {
        for seed in [[0u8; 16], [0xFF; 16], [0x5A; 16]] {
            let text = Guid::random(seed).to_string();
            assert_eq!(&text[14..15], "4", "{text}");
            assert!(matches!(&text[19..20], "8" | "9" | "a" | "b"), "{text}");
        }
        // And is its bytes otherwise.
        assert_eq!(Guid::random([0xFF; 16]).to_string(), "ffffffff-ffff-4fff-bfff-ffffffffffff");
        assert!(!Guid::random([0; 16]).is_zero());
        assert!(Guid::ZERO.is_zero());
    }
}
