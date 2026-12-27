// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The 4-way handshake and the group key handshake (IEEE 802.11-2020,
//! 12.7.6 and 12.7.7): the station side ([`Supplicant`]). The access point
//! side is the tests' (`authenticator`).
//!
//! The supplicant applies the checks the standard requires before it uses
//! anything from the AP:
//!
//! * message 3 must carry message 1's ANonce, a larger replay counter and
//!   a valid MIC;
//! * the RSN element in message 3 must equal the one the AP advertised in
//!   its beacon or probe response, and so must the RSN Extension element:
//!   present in both and equal, or in neither, whatever the AKM;
//! * the key descriptor version must match the negotiated AKM;
//! * key data must be encrypted and contain the GTK (and the IGTK when
//!   management frames are protected);
//! * a key that is already installed is not installed again, so a
//!   retransmitted message 3 or group message 1 is answered without
//!   resetting packet numbers.

use alloc::vec::Vec;

use zeroize::Zeroize;

use crate::crypto::{KeyAlgo, Ptk, Random, aes_unwrap, derive_ptk};
use crate::eapol::{Gtk, Igtk, KeyData, KeyFrame, info, verify_mic};
use crate::frame::Mac;

/// What a handshake asks the caller to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Send this EAPOL frame to the peer (as an EAPOL data frame).
    Send(Vec<u8>),
    /// Install the pairwise temporal key (CCMP).
    InstallPtk { tk: [u8; 16] },
    /// Install a group temporal key with its receive sequence counter.
    InstallGtk { key_id: u8, key: Vec<u8>, rsc: u64 },
    /// Install an integrity group temporal key (BIP).
    InstallIgtk { key_id: u16, key: [u8; 16], ipn: u64 },
    /// The 4-way handshake finished: data may flow.
    Completed,
}

/// Why a handshake message was not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandshakeError {
    Malformed,
    /// Not the message this state expects.
    Unexpected,
    /// The replay counter did not increase.
    Replay,
    /// The MIC did not verify (with a passphrase: usually a wrong one).
    BadMic,
    /// The key descriptor version does not match the AKM.
    BadVersion,
    NonceMismatch,
    /// The RSN element differs from the advertised one.
    RsnMismatch,
    /// Key data could not be decrypted, or a required key is missing.
    BadKeyData,
    /// Too many retransmissions without an answer.
    Timeout,
}

/// What the supplicant needs to know.
#[derive(Clone)]
pub struct SupplicantConfig {
    pub algo: KeyAlgo,
    /// Key descriptor version of the AKM (2 PSK, 3 PSK-SHA256, 0 SAE).
    pub descriptor_version: u16,
    pub pmk: [u8; 32],
    /// The AP's address (authenticator).
    pub aa: Mac,
    /// Our address (supplicant).
    pub spa: Mac,
    /// Our RSN element (whole), as sent in the association request.
    pub own_rsne: Vec<u8>,
    pub own_rsnxe: Option<Vec<u8>>,
    /// The AP's RSN element (whole) from its beacon or probe response.
    pub ap_rsne: Vec<u8>,
    pub ap_rsnxe: Option<Vec<u8>>,
    /// Management frame protection negotiated (an IGTK is required).
    pub pmf: bool,
}

impl Drop for SupplicantConfig {
    fn drop(&mut self) {
        self.pmk.zeroize();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SState {
    /// Waiting for message 1.
    Idle,
    /// Message 2 sent.
    Msg2Sent,
    /// Keys installed.
    Done,
}

/// The station side of the 4-way and group key handshakes.
pub struct Supplicant {
    cfg: SupplicantConfig,
    state: SState,
    /// Replay counter of the last message whose MIC verified.
    last_replay: Option<u64>,
    anonce: Option<[u8; 32]>,
    snonce: [u8; 32],
    /// The PTK derived from the current nonces, not yet confirmed.
    tptk: Option<Ptk>,
    /// The confirmed PTK.
    ptk: Option<Ptk>,
    installed_tk: Option<[u8; 16]>,
    installed_gtk: Option<(u8, Vec<u8>)>,
    installed_igtk: Option<(u16, [u8; 16])>,
    /// MIC failures seen (with a passphrase: probably a wrong one).
    pub mic_failures: u32,
}

/// The copies of the installed keys it keeps (to tell a retransmission from
/// a new key) are zeroed with it, as the PTKs and the PMK are.
impl Drop for Supplicant {
    fn drop(&mut self) {
        if let Some(tk) = &mut self.installed_tk {
            tk.zeroize();
        }
        if let Some((_, gtk)) = &mut self.installed_gtk {
            gtk.zeroize();
        }
        if let Some((_, igtk)) = &mut self.installed_igtk {
            igtk.zeroize();
        }
    }
}

impl Supplicant {
    pub fn new(cfg: SupplicantConfig) -> Supplicant {
        Supplicant {
            cfg,
            state: SState::Idle,
            last_replay: None,
            anonce: None,
            snonce: [0; 32],
            tptk: None,
            ptk: None,
            installed_tk: None,
            installed_gtk: None,
            installed_igtk: None,
            mic_failures: 0,
        }
    }

    pub fn is_complete(&self) -> bool {
        self.state == SState::Done
    }

    /// Whether message 2 went out and message 3 is awaited.
    pub fn awaiting_msg3(&self) -> bool {
        self.state == SState::Msg2Sent
    }

    /// The confirmed PTK.
    pub fn ptk(&self) -> Option<&Ptk> {
        self.ptk.as_ref()
    }

    /// Handles an EAPOL frame from the AP.
    pub fn receive(&mut self, raw: &[u8], rng: &mut dyn Random) -> Result<Vec<Event>, HandshakeError> {
        let f = KeyFrame::parse(raw).map_err(|_| HandshakeError::Malformed)?;
        if f.has(info::REQUEST) || f.has(info::ERROR) || f.has(info::SMK) || !f.has(info::ACK) {
            return Err(HandshakeError::Unexpected);
        }
        if f.descriptor_version() != self.cfg.descriptor_version {
            return Err(HandshakeError::BadVersion);
        }
        if self.last_replay.is_some_and(|r| f.replay <= r) {
            return Err(HandshakeError::Replay);
        }
        match (f.has(info::PAIRWISE), f.has(info::MIC), f.has(info::INSTALL)) {
            (true, false, false) => self.msg1(&f, rng),
            (true, true, true) => self.msg3(&f, raw),
            (false, true, false) if f.has(info::SECURE) => self.group1(&f, raw),
            _ => Err(HandshakeError::Unexpected),
        }
    }

    fn msg1(&mut self, f: &KeyFrame, rng: &mut dyn Random) -> Result<Vec<Event>, HandshakeError> {
        // A retransmitted message 1 (same ANonce) keeps our SNonce, so a
        // message 3 for either copy verifies.
        if self.anonce != Some(f.nonce) {
            rng.fill(&mut self.snonce);
            self.anonce = Some(f.nonce);
            self.tptk =
                Some(derive_ptk(self.cfg.algo, &self.cfg.pmk, &self.cfg.aa, &self.cfg.spa, &f.nonce, &self.snonce));
        }
        let tptk = self.tptk.as_ref().ok_or(HandshakeError::Unexpected)?;
        let mut reply = KeyFrame::new(self.cfg.descriptor_version | info::PAIRWISE | info::MIC, f.replay);
        reply.version = f.version.clamp(1, 2);
        reply.nonce = self.snonce;
        reply.data = self.cfg.own_rsne.clone();
        if let Some(x) = &self.cfg.own_rsnxe {
            reply.data.extend_from_slice(x);
        }
        if self.state != SState::Done {
            self.state = SState::Msg2Sent;
        }
        Ok(alloc::vec![Event::Send(reply.signed(self.cfg.algo, &tptk.kck))])
    }

    fn decrypt_key_data(f: &KeyFrame, kek: &[u8; 16]) -> Result<KeyData, HandshakeError> {
        if !f.has(info::ENCRYPTED) {
            return Err(HandshakeError::BadKeyData);
        }
        let mut plain = aes_unwrap(kek, &f.data).ok_or(HandshakeError::BadKeyData)?;
        let kd = KeyData::parse(&plain).map_err(|_| HandshakeError::BadKeyData);
        // The keys it holds are copied out; the decrypted data does not
        // linger.
        plain.zeroize();
        kd
    }

    fn msg3(&mut self, f: &KeyFrame, raw: &[u8]) -> Result<Vec<Event>, HandshakeError> {
        let Some(anonce) = self.anonce else { return Err(HandshakeError::Unexpected) };
        if f.nonce != anonce {
            return Err(HandshakeError::NonceMismatch);
        }
        let tptk = self.tptk.as_ref().ok_or(HandshakeError::Unexpected)?;
        if !verify_mic(raw, self.cfg.algo, &tptk.kck) {
            self.mic_failures += 1;
            return Err(HandshakeError::BadMic);
        }
        let kd = Self::decrypt_key_data(f, &tptk.kek)?;
        if kd.rsne.first() != Some(&self.cfg.ap_rsne) || kd.rsnxe != self.cfg.ap_rsnxe {
            return Err(HandshakeError::RsnMismatch);
        }
        let gtk = kd.gtk.ok_or(HandshakeError::BadKeyData)?;
        if gtk.key.len() != 16 || (self.cfg.pmf && kd.igtk.is_none()) {
            return Err(HandshakeError::BadKeyData);
        }
        // Accepted: the PTK is confirmed.
        self.last_replay = Some(f.replay);
        let ptk = self.tptk.clone().ok_or(HandshakeError::Unexpected)?;
        let mut reply =
            KeyFrame::new(self.cfg.descriptor_version | info::PAIRWISE | info::MIC | info::SECURE, f.replay);
        reply.version = f.version.clamp(1, 2);
        let mut out = alloc::vec![Event::Send(reply.signed(self.cfg.algo, &ptk.kck))];
        if self.installed_tk != Some(ptk.tk) {
            self.installed_tk = Some(ptk.tk);
            out.push(Event::InstallPtk { tk: ptk.tk });
        }
        out.extend(self.install_group(gtk, kd.igtk, f.rsc));
        self.ptk = Some(ptk);
        if self.state != SState::Done {
            self.state = SState::Done;
            out.push(Event::Completed);
        }
        Ok(out)
    }

    fn install_group(&mut self, gtk: Gtk, igtk: Option<Igtk>, rsc: u64) -> Vec<Event> {
        let mut out = Vec::new();
        if self.installed_gtk.as_ref().map(|(id, k)| (*id, k.as_slice())) != Some((gtk.key_id, gtk.key.as_slice())) {
            if let Some((_, mut old)) = self.installed_gtk.replace((gtk.key_id, gtk.key.clone())) {
                old.zeroize();
            }
            out.push(Event::InstallGtk { key_id: gtk.key_id, key: gtk.key, rsc });
        }
        if let Some(i) = igtk
            && self.installed_igtk != Some((i.key_id, i.key))
        {
            self.installed_igtk = Some((i.key_id, i.key));
            out.push(Event::InstallIgtk { key_id: i.key_id, key: i.key, ipn: i.ipn });
        }
        out
    }

    fn group1(&mut self, f: &KeyFrame, raw: &[u8]) -> Result<Vec<Event>, HandshakeError> {
        if self.state != SState::Done {
            return Err(HandshakeError::Unexpected);
        }
        let ptk = self.ptk.clone().ok_or(HandshakeError::Unexpected)?;
        if !verify_mic(raw, self.cfg.algo, &ptk.kck) {
            self.mic_failures += 1;
            return Err(HandshakeError::BadMic);
        }
        let kd = Self::decrypt_key_data(f, &ptk.kek)?;
        let gtk = kd.gtk.ok_or(HandshakeError::BadKeyData)?;
        if gtk.key.len() != 16 || (self.cfg.pmf && kd.igtk.is_none()) {
            return Err(HandshakeError::BadKeyData);
        }
        self.last_replay = Some(f.replay);
        let mut reply = KeyFrame::new(self.cfg.descriptor_version | info::MIC | info::SECURE, f.replay);
        reply.version = f.version.clamp(1, 2);
        let mut out = alloc::vec![Event::Send(reply.signed(self.cfg.algo, &ptk.kck))];
        out.extend(self.install_group(gtk, kd.igtk, f.rsc));
        Ok(out)
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/wlan/handshake/authenticator.rs"]
pub(crate) mod authenticator;
#[cfg(test)]
#[path = "../../../../verification/unit/libraries/wlan/handshake/tests.rs"]
pub(crate) mod tests;
