// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Bluetooth UUIDs: 128 bits, of which the Bluetooth SIG's own are 16 or 32
//! bits inside its base UUID, `0000xxxx-0000-1000-8000-00805F9B34FB`, and
//! the numbers of the protocols and service classes Veda uses.

use core::fmt;

/// A UUID, its bytes in the standard (big-endian) order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Uuid(pub [u8; 16]);

/// The Bluetooth base UUID.
const BASE: [u8; 16] = [0, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0x80, 0x5F, 0x9B, 0x34, 0xFB];

impl Uuid {
    /// The SIG's UUID of 16 bits `v`.
    pub const fn from_u16(v: u16) -> Uuid {
        Uuid::from_u32(v as u32)
    }

    /// The SIG's UUID of 32 bits `v`.
    pub const fn from_u32(v: u32) -> Uuid {
        let mut b = BASE;
        let v = v.to_be_bytes();
        b[0] = v[0];
        b[1] = v[1];
        b[2] = v[2];
        b[3] = v[3];
        Uuid(b)
    }

    /// The SIG's 16-bit form of this UUID, if it has one.
    pub fn as_u16(&self) -> Option<u16> {
        (self.0[4..] == BASE[4..] && self.0[0] == 0 && self.0[1] == 0)
            .then(|| u16::from_be_bytes([self.0[2], self.0[3]]))
    }

    /// A UUID of 2, 4 or 16 bytes, most significant first (as SDP sends
    /// them).
    pub fn from_be(bytes: &[u8]) -> Option<Uuid> {
        match bytes.len() {
            2 => Some(Uuid::from_u16(u16::from_be_bytes([bytes[0], bytes[1]]))),
            4 => Some(Uuid::from_u32(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))),
            16 => {
                let mut b = [0u8; 16];
                b.copy_from_slice(bytes);
                Some(Uuid(b))
            }
            _ => None,
        }
    }

    /// A UUID of 2, 4 or 16 bytes, least significant first (as inquiry
    /// responses and HCI send them).
    pub fn from_le(bytes: &[u8]) -> Option<Uuid> {
        let mut b = [0u8; 16];
        let n = bytes.len();
        if !matches!(n, 2 | 4 | 16) {
            return None;
        }
        for (i, &x) in bytes.iter().enumerate() {
            b[n - 1 - i] = x;
        }
        Uuid::from_be(&b[..n])
    }

    /// The bytes least significant first (as HCI takes them).
    pub fn to_le(&self) -> [u8; 16] {
        let mut b = self.0;
        b.reverse();
        b
    }
}

impl fmt::Debug for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.as_u16() {
            Some(v) => write!(f, "Uuid(0x{v:04X})"),
            None => write!(f, "Uuid({self})"),
        }
    }
}

impl fmt::Display for Uuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, b) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                f.write_str("-")?;
            }
            write!(f, "{b:02X}")?;
        }
        Ok(())
    }
}

/// Protocols (the Bluetooth assigned numbers' protocol identifiers).
pub mod protocol {
    pub const SDP: u16 = 0x0001;
    pub const RFCOMM: u16 = 0x0003;
    pub const AVCTP: u16 = 0x0017;
    pub const AVDTP: u16 = 0x0019;
    pub const L2CAP: u16 = 0x0100;
}

/// Service classes and profiles.
pub mod service {
    pub const SERVICE_DISCOVERY_SERVER: u16 = 0x1000;
    pub const PUBLIC_BROWSE_ROOT: u16 = 0x1002;
    pub const HEADSET: u16 = 0x1108;
    pub const AUDIO_SOURCE: u16 = 0x110A;
    pub const AUDIO_SINK: u16 = 0x110B;
    pub const AV_REMOTE_CONTROL_TARGET: u16 = 0x110C;
    pub const ADVANCED_AUDIO_DISTRIBUTION: u16 = 0x110D;
    pub const AV_REMOTE_CONTROL: u16 = 0x110E;
    pub const AV_REMOTE_CONTROL_CONTROLLER: u16 = 0x110F;
    pub const HANDSFREE: u16 = 0x111E;
    pub const HANDSFREE_AUDIO_GATEWAY: u16 = 0x111F;
    pub const HUMAN_INTERFACE_DEVICE: u16 = 0x1124;
    pub const PNP_INFORMATION: u16 = 0x1200;
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    #[test]
    fn short_forms_live_in_the_base_uuid() {
        let sink = Uuid::from_u16(service::AUDIO_SINK);
        assert_eq!(format!("{sink}"), "0000110B-0000-1000-8000-00805F9B34FB");
        assert_eq!(sink.as_u16(), Some(0x110B));
        assert_eq!(Uuid::from_u32(0x1234_5678).as_u16(), None);
        assert_eq!(Uuid::from_be(&[0x11, 0x0B]), Some(sink));
        assert_eq!(Uuid::from_le(&[0x0B, 0x11]), Some(sink));
        assert_eq!(Uuid::from_le(&sink.to_le()), Some(sink));
        assert_eq!(Uuid::from_be(&[1, 2, 3]), None);
    }
}
