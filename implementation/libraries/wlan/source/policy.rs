// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Decisions of the Wi-Fi service: which access point to join, whether an
//! access point may be used for a saved network, when to try again after a
//! failure, and when to move to a better access point.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::profile::Profile;
use crate::rsn::Security;
use crate::scan::Bss;

/// Access points weaker than this are not joined automatically.
pub const MIN_JOIN_DBM: i8 = -85;
/// Below this signal level the service looks for a better access point...
pub const ROAM_BELOW_DBM: i8 = -72;
/// ...and moves if one is at least this much stronger.
pub const ROAM_MARGIN_DB: i8 = 10;
/// Retry delays after failures to join automatically (milliseconds).
const BACKOFF_MS: [u64; 6] = [2_000, 4_000, 8_000, 16_000, 32_000, 60_000];
/// Retry delays after the access point did not seem to accept the
/// password (milliseconds): longer, as trying a wrong password over and
/// over could get the device blocked, but never for good, as the evidence
/// is not authenticated and anyone in range could fake it.
const REFUSED_BACKOFF_MS: [u64; 4] = [60_000, 300_000, 900_000, 3_600_000];

/// Whether an access point offering `offered` may be used for a network
/// saved with `saved` security.
///
/// A secured network is never joined through an open access point, a
/// network saved as WPA3 (or one where WPA3 was used) never through an
/// access point offering only WPA2, and unsupported security never.
pub fn security_compatible(saved: Security, sae_used: bool, offered: Security) -> bool {
    if !offered.supported() {
        return false;
    }
    match saved {
        Security::Open => offered == Security::Open,
        Security::Wpa2Personal if !sae_used => {
            matches!(offered, Security::Wpa2Personal | Security::Wpa2Wpa3Personal)
        }
        Security::Wpa2Personal | Security::Wpa3Personal | Security::Wpa2Wpa3Personal if sae_used => {
            matches!(offered, Security::Wpa3Personal | Security::Wpa2Wpa3Personal)
        }
        Security::Wpa3Personal => matches!(offered, Security::Wpa3Personal | Security::Wpa2Wpa3Personal),
        Security::Wpa2Wpa3Personal => {
            matches!(offered, Security::Wpa2Personal | Security::Wpa3Personal | Security::Wpa2Wpa3Personal)
        }
        _ => false,
    }
}

/// Whether an access point offering `offered` may be used to join a network
/// asked for with `wanted` security (`None`: what the network offers) and
/// with or without a passphrase (`sae_used`: as for
/// [`security_compatible`]).
///
/// A passphrase is never used with an open access point: an open "evil
/// twin" of a protected network must not be joined (nor saved as open) when
/// the user gave a password. Without a passphrase only an open network can
/// be joined.
pub fn may_join(wanted: Option<Security>, sae_used: bool, passphrase: bool, offered: Security) -> bool {
    if !offered.supported() || passphrase == (offered == Security::Open) {
        return false;
    }
    wanted.is_none_or(|w| security_compatible(w, sae_used, offered))
}

/// Whether `bss` belongs to the saved network `p` (by name, or for a hidden
/// network an access point that hides its name and has compatible
/// security).
pub fn matches(p: &Profile, bss: &Bss) -> bool {
    let named = bss.ssid == p.ssid || (p.hidden && bss.hidden());
    named && security_compatible(p.security, p.sae_used, bss.security)
}

/// How attractive an access point is (higher is better).
pub fn score(bss: &Bss) -> i32 {
    let mut s = bss.signal_dbm as i32;
    // 5 GHz is usually less crowded.
    if bss.channel > 14 {
        s += 5;
    }
    s
}

/// The best access point for the saved network `p` among `seen`.
pub fn best_for<'a>(p: &Profile, seen: &'a [Bss]) -> Option<&'a Bss> {
    seen.iter().filter(|b| matches(p, b) && b.signal_dbm >= MIN_JOIN_DBM).max_by_key(|b| score(b))
}

/// Failed attempts and the earliest next attempt, per network.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Backoff {
    pub failures: u32,
    /// Attempts whose password the access point did not seem to accept.
    pub refusals: u32,
    pub next_ms: u64,
}

impl Backoff {
    /// Records a failure at `now`.
    pub fn failed(&mut self, now: u64) {
        let delay = BACKOFF_MS[(self.failures as usize).min(BACKOFF_MS.len() - 1)];
        self.failures = self.failures.saturating_add(1);
        self.next_ms = self.next_ms.max(now + delay);
    }

    /// Records at `now` an attempt whose password the access point did not
    /// seem to accept.
    pub fn refused(&mut self, now: u64) {
        let delay = REFUSED_BACKOFF_MS[(self.refusals as usize).min(REFUSED_BACKOFF_MS.len() - 1)];
        self.refusals = self.refusals.saturating_add(1);
        self.next_ms = self.next_ms.max(now + delay);
    }

    pub fn ready(&self, now: u64) -> bool {
        now >= self.next_ms
    }
}

/// Picks the saved network and access point to join automatically: among
/// the auto-connect networks in range whose retry delay has passed, the
/// most recently used one, then the one with the best access point.
/// Returns the index into `profiles`.
pub fn choose<'a>(
    profiles: &[Profile],
    seen: &'a [Bss],
    backoff: &BTreeMap<Vec<u8>, Backoff>,
    now: u64,
) -> Option<(usize, &'a Bss)> {
    profiles
        .iter()
        .enumerate()
        .filter(|(_, p)| p.auto_connect)
        .filter(|(_, p)| backoff.get(&p.ssid).is_none_or(|b| b.ready(now)))
        .filter_map(|(i, p)| best_for(p, seen).map(|b| (i, b)))
        .max_by_key(|(i, b)| (profiles[*i].last_connected, score(b)))
}

/// Whether to move from the current access point (heard at
/// `current_dbm`) to another one of the same network, and which.
pub fn roam_target<'a>(p: &Profile, current: &[u8; 6], current_dbm: i8, seen: &'a [Bss]) -> Option<&'a Bss> {
    if current_dbm >= ROAM_BELOW_DBM {
        return None;
    }
    seen.iter()
        .filter(|b| b.bssid != *current && matches(p, b))
        .filter(|b| b.signal_dbm as i16 >= current_dbm as i16 + ROAM_MARGIN_DB as i16)
        .max_by_key(|b| score(b))
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/wlan/policy/tests.rs"]
mod tests;
