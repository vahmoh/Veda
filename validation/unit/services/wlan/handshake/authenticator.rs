// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The access point side of the handshakes, for the tests: Veda is never an
//! access point.

use alloc::vec::Vec;

use zeroize::Zeroize;

use super::{Event, HandshakeError};
use crate::crypto::{KeyAlgo, Ptk, Random, aes_wrap, derive_ptk};
use crate::eapol::{self, KeyData, KeyFrame, info, verify_mic};
use crate::frame::Mac;

/// The group keys an access point hands out.
#[derive(Clone)]
pub struct GroupKeys {
    pub gtk_id: u8,
    pub gtk: [u8; 16],
    /// The GTK's current transmit packet number (stations start from it).
    pub gtk_pn: u64,
    pub igtk: Option<(u16, [u8; 16], u64)>,
}

impl Drop for GroupKeys {
    fn drop(&mut self) {
        self.gtk.zeroize();
        if let Some((_, k, _)) = &mut self.igtk {
            k.zeroize();
        }
    }
}

/// What the authenticator needs to know.
#[derive(Clone)]
pub struct AuthenticatorConfig {
    pub algo: KeyAlgo,
    pub descriptor_version: u16,
    pub pmk: [u8; 32],
    pub aa: Mac,
    pub spa: Mac,
    /// The AP's RSN element (whole), as in its beacon.
    pub ap_rsne: Vec<u8>,
    pub ap_rsnxe: Option<Vec<u8>>,
    /// The station's RSN element (whole) from its association request.
    pub sta_rsne: Vec<u8>,
}

impl Drop for AuthenticatorConfig {
    fn drop(&mut self) {
        self.pmk.zeroize();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AState {
    Idle,
    Msg1Sent,
    Msg3Sent,
    Done,
    GroupSent,
}

/// Most transmissions of one handshake message.
pub const MAX_ATTEMPTS: u32 = 4;

/// The access point side of the handshakes.
pub struct Authenticator {
    pub(super) cfg: AuthenticatorConfig,
    state: AState,
    replay: u64,
    anonce: [u8; 32],
    ptk: Option<Ptk>,
    attempts: u32,
    group: Option<GroupKeys>,
}

impl Authenticator {
    pub fn new(cfg: AuthenticatorConfig) -> Authenticator {
        Authenticator { cfg, state: AState::Idle, replay: 0, anonce: [0; 32], ptk: None, attempts: 0, group: None }
    }

    pub fn is_complete(&self) -> bool {
        matches!(self.state, AState::Done | AState::GroupSent)
    }

    /// The temporal key once the handshake completed.
    pub fn tk(&self) -> Option<[u8; 16]> {
        if self.is_complete() { self.ptk.as_ref().map(|p| p.tk) } else { None }
    }

    fn next_replay(&mut self) -> u64 {
        self.replay += 1;
        self.replay
    }

    /// Starts the 4-way handshake: returns message 1.
    pub fn start(&mut self, group: GroupKeys, rng: &mut dyn Random) -> Vec<u8> {
        rng.fill(&mut self.anonce);
        self.group = Some(group);
        self.state = AState::Msg1Sent;
        self.attempts = 1;
        self.ptk = None;
        self.msg1()
    }

    fn msg1(&mut self) -> Vec<u8> {
        let mut f = KeyFrame::new(self.cfg.descriptor_version | info::PAIRWISE | info::ACK, self.next_replay());
        f.key_len = 16;
        f.nonce = self.anonce;
        f.encode()
    }

    fn group_key_data(&self) -> Vec<u8> {
        let mut kd = Vec::new();
        if let Some(g) = &self.group {
            kd.extend(eapol::gtk_kde(g.gtk_id, true, &g.gtk));
            if let Some((id, key, ipn)) = g.igtk {
                kd.extend(eapol::igtk_kde(id, ipn, &key));
            }
        }
        kd
    }

    fn msg3(&mut self) -> Option<Vec<u8>> {
        let ptk = self.ptk.clone()?;
        let gtk_pn = self.group.as_ref()?.gtk_pn;
        let mut kd = self.cfg.ap_rsne.clone();
        if let Some(x) = &self.cfg.ap_rsnxe {
            kd.extend_from_slice(x);
        }
        kd.extend(self.group_key_data());
        eapol::pad(&mut kd);
        let bits = self.cfg.descriptor_version
            | info::PAIRWISE
            | info::INSTALL
            | info::ACK
            | info::MIC
            | info::SECURE
            | info::ENCRYPTED;
        let mut f = KeyFrame::new(bits, self.next_replay());
        f.key_len = 16;
        f.nonce = self.anonce;
        f.rsc = gtk_pn;
        f.data = aes_wrap(&ptk.kek, &kd)?;
        kd.zeroize();
        Some(f.signed(self.cfg.algo, &ptk.kck))
    }

    fn group_msg1(&mut self) -> Option<Vec<u8>> {
        let ptk = self.ptk.clone()?;
        let gtk_pn = self.group.as_ref()?.gtk_pn;
        let mut kd = self.group_key_data();
        eapol::pad(&mut kd);
        let bits = self.cfg.descriptor_version | info::ACK | info::MIC | info::SECURE | info::ENCRYPTED;
        let mut f = KeyFrame::new(bits, self.next_replay());
        f.rsc = gtk_pn;
        f.data = aes_wrap(&ptk.kek, &kd)?;
        kd.zeroize();
        Some(f.signed(self.cfg.algo, &ptk.kck))
    }

    /// Handles an EAPOL frame from the station.
    pub fn receive(&mut self, raw: &[u8]) -> Result<Vec<Event>, HandshakeError> {
        let f = KeyFrame::parse(raw).map_err(|_| HandshakeError::Malformed)?;
        if f.has(info::ACK) || !f.has(info::MIC) {
            return Err(HandshakeError::Unexpected);
        }
        if f.descriptor_version() != self.cfg.descriptor_version {
            return Err(HandshakeError::BadVersion);
        }
        if f.replay != self.replay {
            return Err(HandshakeError::Replay);
        }
        match self.state {
            AState::Msg1Sent if f.has(info::PAIRWISE) && !f.has(info::SECURE) => {
                let ptk = derive_ptk(self.cfg.algo, &self.cfg.pmk, &self.cfg.aa, &self.cfg.spa, &self.anonce, &f.nonce);
                if !verify_mic(raw, self.cfg.algo, &ptk.kck) {
                    // The passphrases differ; message 1 will be retried.
                    return Err(HandshakeError::BadMic);
                }
                let kd = KeyData::parse(&f.data).map_err(|_| HandshakeError::Malformed)?;
                if kd.rsne.first() != Some(&self.cfg.sta_rsne) {
                    return Err(HandshakeError::RsnMismatch);
                }
                self.ptk = Some(ptk);
                self.state = AState::Msg3Sent;
                self.attempts = 1;
                let m3 = self.msg3().ok_or(HandshakeError::BadKeyData)?;
                Ok(alloc::vec![Event::Send(m3)])
            }
            AState::Msg3Sent if f.has(info::PAIRWISE) && f.has(info::SECURE) => {
                let ptk = self.ptk.as_ref().ok_or(HandshakeError::Unexpected)?;
                if !verify_mic(raw, self.cfg.algo, &ptk.kck) {
                    return Err(HandshakeError::BadMic);
                }
                self.state = AState::Done;
                Ok(alloc::vec![Event::InstallPtk { tk: ptk.tk }, Event::Completed])
            }
            AState::GroupSent if !f.has(info::PAIRWISE) => {
                let ptk = self.ptk.as_ref().ok_or(HandshakeError::Unexpected)?;
                if !verify_mic(raw, self.cfg.algo, &ptk.kck) {
                    return Err(HandshakeError::BadMic);
                }
                self.state = AState::Done;
                Ok(Vec::new())
            }
            _ => Err(HandshakeError::Unexpected),
        }
    }

    /// The handshake timer expired: the message to send again (with a new
    /// replay counter), `Ok(None)` if nothing is pending, or
    /// `Err(Timeout)` once the attempts are used up.
    pub fn retransmit(&mut self) -> Result<Option<Vec<u8>>, HandshakeError> {
        if !matches!(self.state, AState::Msg1Sent | AState::Msg3Sent | AState::GroupSent) {
            return Ok(None);
        }
        if self.attempts >= MAX_ATTEMPTS {
            return Err(HandshakeError::Timeout);
        }
        self.attempts += 1;
        let msg = match self.state {
            AState::Msg1Sent => Some(self.msg1()),
            AState::Msg3Sent => self.msg3(),
            _ => self.group_msg1(),
        };
        Ok(msg)
    }

    /// Distributes new group keys (the group key handshake). Returns group
    /// message 1, or `None` before the 4-way handshake completed.
    pub fn rekey_group(&mut self, group: GroupKeys) -> Option<Vec<u8>> {
        if !self.is_complete() {
            return None;
        }
        self.group = Some(group);
        self.state = AState::GroupSent;
        self.attempts = 1;
        self.group_msg1()
    }
}
