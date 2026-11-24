// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Bluetooth service's settings and paired devices, and their file
//! format.
//!
//! The file is plain text, one `key=value` per line: the settings first,
//! then one block per paired device.
//!
//! ```text
//! # Veda's Bluetooth settings and paired devices
//! version=1
//! powered=1
//! name=56656461205043
//! device
//! address=00:1B:66:AA:BB:CC
//! name=57482d31303030584d34
//! class=240404
//! key=000102030405060708090a0b0c0d0e0f
//! keytype=4
//! pin=0
//! audio=1
//! avdtp=0103
//! auto=1
//! last=1790000000
//! end
//! ```
//!
//! Names and keys are hexadecimal, so any bytes survive and nothing needs
//! escaping. The parser accepts anything: unknown keys are ignored, a block
//! without an address or a key is skipped, and the number and size of
//! entries are bounded, so a damaged file loses at most what is damaged.
//! A device's link key is a secret (whoever has it can pass for the
//! computer to the device): it is zeroed when its record goes, and never
//! shown.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use proto::bluetooth::{Address, LinkKey, format_address, parse_address};
use zeroize::Zeroize;

use crate::eir::clean_name;

/// Most paired devices remembered.
pub const MAX_DEVICES: usize = 64;
/// Longest file accepted.
pub const MAX_FILE: usize = 64 * 1024;

/// A link key's value: zeroed when it goes.
#[derive(Clone, PartialEq, Eq)]
pub struct Key(pub [u8; 16]);

impl Drop for Key {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl core::fmt::Debug for Key {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Key(..)")
    }
}

/// A paired device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    pub address: Address,
    pub name: String,
    /// Its class of device.
    pub class: u32,
    /// The link key the controller made when it paired, its type, and its
    /// PIN's length (for legacy pairing).
    pub key: Key,
    pub key_type: u8,
    pub pin_length: u8,
    /// It is an A2DP sink, and the AVDTP version its record says.
    pub audio: bool,
    pub avdtp: Option<u16>,
    /// Connect it by itself when it comes back.
    pub auto_connect: bool,
    /// Unix time of the last connection (0 = never).
    pub last_connected: u64,
}

impl Paired {
    /// The key as the controller takes it back.
    pub fn link_key(&self) -> LinkKey {
        LinkKey { peer: self.address, kind: self.key_type, value: self.key.0, pin_length: self.pin_length }
    }
}

/// What the file holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Bluetooth is on (it is unless the user turned it off).
    pub powered: bool,
    /// The name other devices see the computer by (the default if none).
    pub name: Option<String>,
    pub devices: Vec<Paired>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { powered: true, name: None, devices: Vec::new() }
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Reads the file; whatever cannot be read is left out.
pub fn parse(data: &[u8]) -> Settings {
    let mut settings = Settings::default();
    if data.len() > MAX_FILE {
        return settings;
    }
    let Ok(text) = core::str::from_utf8(data) else { return settings };
    let mut block: Option<Block> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match line {
            "device" => block = Some(Block::default()),
            "end" => {
                if let Some(device) = block.take().and_then(Block::finish)
                    && settings.devices.len() < MAX_DEVICES
                    && !settings.devices.iter().any(|d| d.address == device.address)
                {
                    settings.devices.push(device);
                }
            }
            _ => {
                let Some((key, value)) = line.split_once('=') else { continue };
                match &mut block {
                    Some(b) => b.set(key, value),
                    None => match key {
                        "powered" => settings.powered = value != "0",
                        "name" => {
                            settings.name =
                                unhex(value).and_then(|n| clean_name(&n)).filter(|n| proto::bluetooth::valid_name(n))
                        }
                        _ => {}
                    },
                }
            }
        }
    }
    if let Some(mut b) = block {
        // A block without its end: the file was cut short.
        b.key.zeroize();
    }
    settings
}

/// A device's block, as it is read.
#[derive(Default)]
struct Block {
    address: Option<Address>,
    name: Option<String>,
    class: u32,
    key: Vec<u8>,
    key_type: Option<u8>,
    pin_length: u8,
    audio: bool,
    avdtp: Option<u16>,
    auto_connect: bool,
    last_connected: u64,
}

impl Block {
    fn set(&mut self, key: &str, value: &str) {
        match key {
            "address" => self.address = parse_address(value),
            "name" => self.name = unhex(value).and_then(|n| clean_name(&n)),
            "class" => self.class = u32::from_str_radix(value, 16).unwrap_or(0) & 0xFF_FFFF,
            "key" => {
                self.key.zeroize();
                self.key = unhex(value).unwrap_or_default();
            }
            "keytype" => self.key_type = value.parse().ok(),
            "pin" => self.pin_length = value.parse().unwrap_or(0).min(16),
            "audio" => self.audio = value == "1",
            "avdtp" => self.avdtp = u16::from_str_radix(value, 16).ok(),
            "auto" => self.auto_connect = value == "1",
            "last" => self.last_connected = value.parse().unwrap_or(0),
            _ => {}
        }
    }

    fn finish(mut self) -> Option<Paired> {
        let key: [u8; 16] = self.key.as_slice().try_into().ok()?;
        self.key.zeroize();
        let address = self.address?;
        Some(Paired {
            address,
            name: self.name.take().unwrap_or_else(|| format_address(&address)),
            class: self.class,
            key: Key(key),
            key_type: self.key_type?,
            pin_length: self.pin_length,
            audio: self.audio,
            avdtp: self.avdtp,
            auto_connect: self.auto_connect,
            last_connected: self.last_connected,
        })
    }
}

/// Writes the file. The text holds the keys: the caller zeroes it once it
/// is written.
pub fn serialize(settings: &Settings) -> String {
    let mut s = String::from("# Veda's Bluetooth settings and paired devices\nversion=1\n");
    let _ = writeln!(s, "powered={}", settings.powered as u8);
    if let Some(name) = &settings.name {
        let _ = writeln!(s, "name={}", hex(name.as_bytes()));
    }
    for d in settings.devices.iter().take(MAX_DEVICES) {
        let mut key = hex(&d.key.0);
        let _ = writeln!(
            s,
            "device\naddress={}\nname={}\nclass={:06x}\nkey={}\nkeytype={}\npin={}\naudio={}\n{}auto={}\nlast={}\nend",
            format_address(&d.address),
            hex(d.name.as_bytes()),
            d.class,
            key,
            d.key_type,
            d.pin_length,
            d.audio as u8,
            d.avdtp.map(|v| alloc::format!("avdtp={v:04x}\n")).unwrap_or_default(),
            d.auto_connect as u8,
            d.last_connected,
        );
        key.zeroize();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn headphones() -> Paired {
        Paired {
            address: [0x00, 0x1B, 0x66, 0xAA, 0xBB, 0xCC],
            name: "WH-1000XM4".into(),
            class: 0x240404,
            key: Key(core::array::from_fn(|i| i as u8)),
            key_type: 4,
            pin_length: 0,
            audio: true,
            avdtp: Some(0x0103),
            auto_connect: true,
            last_connected: 1_790_000_000,
        }
    }

    #[test]
    fn settings_round_trip() {
        let s = Settings { powered: false, name: Some("Vahid's PC".into()), devices: vec![headphones()] };
        let text = serialize(&s);
        assert!(text.contains("key=000102030405060708090a0b0c0d0e0f"));
        assert_eq!(parse(text.as_bytes()), s);
        assert_eq!(parse(b""), Settings::default());
    }

    #[test]
    fn damage_loses_only_what_is_damaged() {
        let mut text = serialize(&Settings { devices: vec![headphones()], ..Settings::default() });
        // A device without a key, one with a short key, one cut off.
        text.push_str("device\naddress=11:22:33:44:55:66\nkeytype=4\nend\n");
        text.push_str("device\naddress=11:22:33:44:55:67\nkey=0011\nkeytype=4\nend\n");
        text.push_str("device\naddress=11:22:33:44:55:68\nkey=000102030405060708090a0b0c0d0e0f\n");
        // A repeat of the first device's address.
        text.push_str(&serialize(&Settings { devices: vec![headphones()], ..Settings::default() }));
        let s = parse(text.as_bytes());
        assert_eq!(s.devices, [headphones()]);
        // Not text at all.
        assert_eq!(parse(&[0xFF, 0xFE, 0x00]), Settings::default());
        // A name the computer may not have is not taken.
        assert_eq!(parse(b"name=0a\n").name, None);
    }

    #[test]
    fn keys_stay_out_of_debug() {
        let shown = alloc::format!("{:?}", headphones());
        assert!(shown.contains("Key(..)") && !shown.contains("15"), "{shown}");
    }
}
