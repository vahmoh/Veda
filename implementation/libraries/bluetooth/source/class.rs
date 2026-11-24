// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The class of device (the Bluetooth assigned numbers' Baseband section):
//! 24 bits a device sends while it is found, saying what it is (its major
//! and minor device class) and what it serves (its major service classes).

use proto::bluetooth::DeviceKind;

/// Major service class bits.
pub mod services {
    pub const LIMITED_DISCOVERABLE: u32 = 1 << 13;
    pub const POSITIONING: u32 = 1 << 16;
    pub const NETWORKING: u32 = 1 << 17;
    /// It plays (printers, speakers, headphones).
    pub const RENDERING: u32 = 1 << 18;
    /// It records (scanners, microphones, an audio source).
    pub const CAPTURING: u32 = 1 << 19;
    pub const OBJECT_TRANSFER: u32 = 1 << 20;
    pub const AUDIO: u32 = 1 << 21;
    pub const TELEPHONY: u32 = 1 << 22;
    pub const INFORMATION: u32 = 1 << 23;
}

/// Major device classes.
pub mod major {
    pub const MISCELLANEOUS: u8 = 0x00;
    pub const COMPUTER: u8 = 0x01;
    pub const PHONE: u8 = 0x02;
    pub const NETWORK_ACCESS: u8 = 0x03;
    pub const AUDIO_VIDEO: u8 = 0x04;
    pub const PERIPHERAL: u8 = 0x05;
    pub const IMAGING: u8 = 0x06;
    pub const WEARABLE: u8 = 0x07;
    pub const TOY: u8 = 0x08;
    pub const HEALTH: u8 = 0x09;
    pub const UNCATEGORIZED: u8 = 0x1F;
}

/// A class of device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Class(pub u32);

impl Class {
    /// The class an inquiry response or HCI carries (three bytes, least
    /// significant first).
    pub fn from_le(b: [u8; 3]) -> Class {
        Class(u32::from_le_bytes([b[0], b[1], b[2], 0]))
    }

    pub fn major(self) -> u8 {
        ((self.0 >> 8) & 0x1F) as u8
    }

    /// The minor device class: its six bits, as the major class gives them
    /// meaning.
    pub fn minor(self) -> u8 {
        ((self.0 >> 2) & 0x3F) as u8
    }

    pub fn has(self, service: u32) -> bool {
        self.0 & service != 0
    }

    /// What the device is.
    pub fn kind(self) -> DeviceKind {
        let minor = self.minor();
        match self.major() {
            major::COMPUTER => DeviceKind::Computer,
            major::PHONE => DeviceKind::Phone,
            major::AUDIO_VIDEO => match minor {
                // Wearable headset, hands-free, headphones.
                0x01 | 0x02 | 0x06 => DeviceKind::Headphones,
                // Loudspeaker, portable audio, hi-fi.
                0x05 | 0x07 | 0x0A => DeviceKind::Speaker,
                0x08 => DeviceKind::CarAudio,
                _ => DeviceKind::AudioVideo,
            },
            major::PERIPHERAL => match (minor >> 4, minor & 0x0F) {
                // Joysticks and gamepads.
                (_, 0x01 | 0x02) => DeviceKind::Gamepad,
                (0b01, _) | (0b11, _) => DeviceKind::Keyboard,
                (0b10, _) => DeviceKind::Mouse,
                _ => DeviceKind::Other,
            },
            major::IMAGING if minor & 0x20 != 0 => DeviceKind::Printer,
            major::WEARABLE => DeviceKind::Wearable,
            major::NETWORK_ACCESS | major::IMAGING | major::TOY | major::HEALTH => DeviceKind::Other,
            _ => DeviceKind::Unknown,
        }
    }

    /// Whether the device seems to play audio, before its services are
    /// known: an audio device of a playing kind, or one that says it
    /// renders audio.
    pub fn plays_audio(self) -> bool {
        matches!(self.kind(), DeviceKind::Headphones | DeviceKind::Speaker | DeviceKind::CarAudio)
            || (self.has(services::AUDIO) && self.has(services::RENDERING))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_say_what_devices_are() {
        // Sony's WH-1000XM4: audio, rendering; audio/video, wearable headset.
        let headphones = Class(0x240404);
        assert_eq!(headphones.major(), major::AUDIO_VIDEO);
        assert_eq!(headphones.kind(), DeviceKind::Headphones);
        assert!(headphones.plays_audio());
        // A Bose SoundLink speaker: audio, rendering; loudspeaker.
        assert_eq!(Class(0x240414).kind(), DeviceKind::Speaker);
        // A smartphone: telephony, object transfer...; phone, smartphone.
        let phone = Class(0x5A020C);
        assert_eq!(phone.kind(), DeviceKind::Phone);
        assert!(!phone.plays_audio());
        // A laptop.
        assert_eq!(Class(0x0C010C).kind(), DeviceKind::Computer);
        // A keyboard, a mouse, a gamepad.
        assert_eq!(Class(0x002540).kind(), DeviceKind::Keyboard);
        assert_eq!(Class(0x002580).kind(), DeviceKind::Mouse);
        assert_eq!(Class(0x002508).kind(), DeviceKind::Gamepad);
        assert_eq!(Class(0x000680).kind(), DeviceKind::Printer);
        assert_eq!(Class(0).kind(), DeviceKind::Unknown);
        assert_eq!(Class::from_le([0x04, 0x04, 0x24]), headphones);
    }
}
