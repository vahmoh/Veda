// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Saved networks and their file format.
//!
//! The file is plain text, one `key=value` per line, one block per network:
//!
//! ```text
//! # Veda saved Wi-Fi networks
//! version=1
//! network
//! ssid=56696e646f777320486f6d65
//! security=wpa2
//! passphrase=636f727265637420686f727365
//! auto=1
//! hidden=0
//! sae=0
//! last=1790000000
//! end
//! ```
//!
//! SSIDs and passphrases are stored as hexadecimal, so any bytes survive and
//! no escaping is needed. The parser accepts anything: unknown keys are
//! ignored, a malformed block is skipped, and the number and size of entries
//! are bounded, so a damaged file loses at most the damaged entries.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use crate::rsn::Security;

/// Most networks remembered.
pub const MAX_PROFILES: usize = 64;
/// Longest file accepted.
pub const MAX_FILE: usize = 64 * 1024;

/// A remembered network.
#[derive(Clone, PartialEq, Eq)]
pub struct Profile {
    pub ssid: Vec<u8>,
    /// The security the network had when it was saved.
    pub security: Security,
    /// The passphrase (8-63 characters or 64 hex digits); `None` for open
    /// networks.
    pub passphrase: Option<String>,
    /// Join automatically when in range.
    pub auto_connect: bool,
    /// The network does not broadcast its SSID.
    pub hidden: bool,
    /// WPA3 (SAE) was used successfully: from then on the network is only
    /// joined with WPA3, so an access point offering only WPA2 under the
    /// same name is not trusted.
    pub sae_used: bool,
    /// Unix time of the last successful connection (0 = never).
    pub last_connected: u64,
}

impl core::fmt::Debug for Profile {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Profile")
            .field("ssid", &String::from_utf8_lossy(&self.ssid))
            .field("security", &self.security)
            .field("passphrase", &self.passphrase.as_ref().map(|_| ".."))
            .field("auto_connect", &self.auto_connect)
            .field("hidden", &self.hidden)
            .field("sae_used", &self.sae_used)
            .field("last_connected", &self.last_connected)
            .finish()
    }
}

/// What a passphrase and an SSID may be: the protocol's rules, which the
/// service's clients check before they ask.
pub use proto::wlan::{valid_passphrase, valid_ssid};

fn security_name(s: Security) -> &'static str {
    match s {
        Security::Open => "open",
        Security::Wep => "wep",
        Security::WpaTkip => "wpa",
        Security::Wpa2Personal => "wpa2",
        Security::Wpa3Personal => "wpa3",
        Security::Wpa2Wpa3Personal => "wpa2-wpa3",
        Security::Enterprise => "enterprise",
        Security::Owe => "owe",
    }
}

fn parse_security(s: &str) -> Option<Security> {
    Some(match s {
        "open" => Security::Open,
        "wpa2" => Security::Wpa2Personal,
        "wpa3" => Security::Wpa3Personal,
        "wpa2-wpa3" => Security::Wpa2Wpa3Personal,
        // Networks we cannot join are never saved.
        _ => return None,
    })
}

/// Appends `bytes` in lower-case hexadecimal, as the file keeps names and
/// passphrases (without branches on their bytes: passphrases are secret).
fn hex(out: &mut String, bytes: &[u8]) {
    out.push_str(&base16ct::lower::encode_string(bytes));
}

/// The bytes of hexadecimal digits of either case.
fn unhex(s: &str) -> Option<Vec<u8>> {
    base16ct::mixed::decode_vec(s).ok()
}

/// Writes the file for `profiles`.
pub fn serialize(profiles: &[Profile]) -> String {
    let mut s = String::from("# Veda saved Wi-Fi networks\nversion=1\n");
    for p in profiles.iter().take(MAX_PROFILES) {
        s.push_str("network\nssid=");
        hex(&mut s, &p.ssid);
        let _ = write!(s, "\nsecurity={}\n", security_name(p.security));
        if let Some(pass) = &p.passphrase {
            s.push_str("passphrase=");
            hex(&mut s, pass.as_bytes());
            s.push('\n');
        }
        let _ = write!(
            s,
            "auto={}\nhidden={}\nsae={}\nlast={}\nend\n",
            p.auto_connect as u8, p.hidden as u8, p.sae_used as u8, p.last_connected
        );
    }
    s
}

/// Reads the file, keeping every well-formed network (the first of any
/// duplicates).
pub fn parse(data: &[u8]) -> Vec<Profile> {
    let mut out: Vec<Profile> = Vec::new();
    let text = String::from_utf8_lossy(&data[..data.len().min(MAX_FILE)]);
    let mut cur: Option<Draft> = None;
    for line in text.lines() {
        let line = line.trim();
        match line {
            "network" => cur = Some(Draft::default()),
            "end" => {
                if let Some(p) = cur.take().and_then(Draft::finish)
                    && out.len() < MAX_PROFILES
                    && !out.iter().any(|q| q.ssid == p.ssid)
                {
                    out.push(p);
                }
            }
            _ => {
                if let (Some(d), Some((k, v))) = (cur.as_mut(), line.split_once('=')) {
                    d.set(k.trim(), v.trim());
                }
            }
        }
    }
    out
}

#[derive(Default)]
struct Draft {
    ssid: Option<Vec<u8>>,
    security: Option<Security>,
    passphrase: Option<String>,
    bad: bool,
    auto_connect: bool,
    hidden: bool,
    sae_used: bool,
    last_connected: u64,
}

impl Draft {
    fn set(&mut self, k: &str, v: &str) {
        let flag = |v: &str| v == "1";
        match k {
            "ssid" => self.ssid = unhex(v).filter(|s| valid_ssid(s)),
            "security" => self.security = parse_security(v),
            "passphrase" => match unhex(v).and_then(|b| String::from_utf8(b).ok()) {
                Some(p) if valid_passphrase(&p) => self.passphrase = Some(p),
                _ => self.bad = true,
            },
            "auto" => self.auto_connect = flag(v),
            "hidden" => self.hidden = flag(v),
            "sae" => self.sae_used = flag(v),
            "last" => self.last_connected = v.parse().unwrap_or(0),
            _ => {}
        }
    }

    fn finish(self) -> Option<Profile> {
        let security = self.security?;
        let needs_password = security != Security::Open;
        if self.bad || needs_password != self.passphrase.is_some() {
            return None;
        }
        Some(Profile {
            ssid: self.ssid?,
            security,
            passphrase: self.passphrase,
            auto_connect: self.auto_connect,
            hidden: self.hidden,
            sae_used: self.sae_used && security != Security::Open,
            last_connected: self.last_connected,
        })
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/wlan/profile/tests.rs"]
mod tests;
