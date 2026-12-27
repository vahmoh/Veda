// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Scanning: turning beacons and probe responses into BSS descriptions,
//! and building probe requests (the program's own part is `mod.rs`, beside
//! this).

use alloc::vec::Vec;

use crate::frame::{self, BeaconBody, Header, Mac, mgmt};
use crate::ie::{self, Elements};
use crate::rsn::{Rsne, Security, classify};

/// An access point heard during a scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bss {
    pub bssid: Mac,
    /// The SSID (empty for a hidden network's beacons).
    pub ssid: Vec<u8>,
    pub channel: u8,
    pub signal_dbm: i8,
    /// Beacon interval in time units (1.024 ms).
    pub beacon_interval: u16,
    pub capability: u16,
    pub rates: Vec<u8>,
    /// The RSN element, whole (as it must reappear in message 3).
    pub rsne: Option<Vec<u8>>,
    /// The RSN Extension element, whole.
    pub rsnx: Option<Vec<u8>>,
    pub security: Security,
    /// Management frame protection: 0 none, 1 capable, 2 required.
    pub pmf: u8,
    /// SAE hash-to-element is supported.
    pub h2e: bool,
    /// When it was last heard (milliseconds, caller's clock).
    pub seen_ms: u64,
}

impl Bss {
    /// Whether the SSID is hidden in this frame (empty or all zeros).
    pub fn hidden(&self) -> bool {
        self.ssid.iter().all(|&b| b == 0)
    }
}

fn whole(eid: u8, body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(body.len() + 2);
    v.push(eid);
    v.push(body.len() as u8);
    v.extend_from_slice(body);
    v
}

/// Parses a beacon or probe response heard on `channel` at `signal_dbm`.
pub fn parse_bss(f: &[u8], channel: u8, signal_dbm: i8, now_ms: u64) -> Option<Bss> {
    let h = Header::parse(f)?;
    if !h.fc.is_management() || !matches!(h.fc.subtype(), mgmt::BEACON | mgmt::PROBE_RESP) || h.fc.protected() {
        return None;
    }
    let body = BeaconBody::parse(&f[h.len..])?;
    let e = Elements::parse(body.ies).ok()?;
    let rsne_parsed = e.rsn.and_then(|b| Rsne::parse(b).ok());
    let privacy = body.capability & frame::capab::PRIVACY != 0;
    let security = if e.rsn.is_some() && rsne_parsed.is_none() {
        // An RSN element we cannot parse: never treat it as open.
        Security::Enterprise
    } else {
        classify(privacy, rsne_parsed.as_ref(), e.wpa1)
    };
    let pmf = match &rsne_parsed {
        Some(r) if r.mfpr() => 2,
        Some(r) if r.mfpc() => 1,
        _ => 0,
    };
    Some(Bss {
        bssid: h.addr3,
        ssid: e.ssid.unwrap_or(&[]).to_vec(),
        channel: e.channel().unwrap_or(channel),
        signal_dbm,
        beacon_interval: body.interval,
        capability: body.capability,
        rates: e.rates.clone(),
        rsne: e.rsn.map(|b| whole(ie::id::RSN, b)),
        rsnx: e.rsnx.map(|b| whole(ie::id::RSNX, b)),
        security,
        pmf,
        h2e: e.sae_h2e(),
        seen_ms: now_ms,
    })
}

/// A probe request on `channel` (broadcast, for one SSID or any).
pub fn probe_request(own: &Mac, ssid: Option<&[u8]>, channel: u8, seq: u16) -> Vec<u8> {
    let ies = ie::Builder::new().ssid(ssid.unwrap_or(&[])).rates(ie::rates_for(channel)).build();
    frame::management(mgmt::PROBE_REQ, &frame::BROADCAST, own, &frame::BROADCAST, seq, &ies)
}

#[cfg(test)]
#[path = "../../../../../verification/unit/services/wlan/scan/tests.rs"]
mod tests;
