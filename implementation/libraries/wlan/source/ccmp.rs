// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! CCMP-128 (IEEE 802.11-2020, 12.5.3) for data and robust management
//! frames, and BIP-CMAC-128 (12.5.4) for group-addressed management
//! frames.
//!
//! The additional authenticated data and the nonce are built from the MAC
//! header exactly as the standard masks it; the eight CCMP test MPDUs of
//! IEEE 802.11i (with QoS, four-address and odd frame-control fields) and
//! the BIP test frame pin the construction down in the tests.

use alloc::vec::Vec;

use aes::Aes128;
use ccm::aead::{AeadInOut, KeyInit};
use ccm::consts::{U8, U13};

use crate::crypto::{aes_cmac, ct_eq};
use crate::frame::{self, FrameControl};

type Ccm128 = ccm::Ccm<Aes128, U8, U13>;

/// Bytes CCMP adds to a frame: the 8-byte CCMP header and the 8-byte MIC.
pub const CCMP_OVERHEAD: usize = 16;
/// Length of the Management MIC element (BIP-CMAC-128).
pub const MMIE_LEN: usize = 18;
/// Element ID of the Management MIC element.
pub const MMIE_ID: u8 = 76;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CcmpError {
    /// Too short, not protected, or the Ext IV bit is clear.
    Malformed,
    /// The MIC did not verify (wrong key or a forged frame).
    BadMic,
}

/// Builds the AAD and nonce for a header (the frame control as sent).
fn aad_and_nonce(header: &[u8], pn: u64) -> (Vec<u8>, [u8; 13]) {
    let fc = FrameControl::from_bytes([header[0], header[1]]);
    let data = fc.is_data();
    let qos = fc.is_qos_data();
    let mut aad = Vec::with_capacity(30);
    // Frame control: subtype bits b4-b6 of data frames, Retry, PwrMgt and
    // MoreData masked; Protected set; Order masked in QoS data frames.
    aad.push(if data { header[0] & 0x8F } else { header[0] });
    let mut fc1 = (header[1] & !0x38) | 0x40;
    if qos {
        fc1 &= !0x80;
    }
    aad.push(fc1);
    // A1, A2, A3.
    aad.extend_from_slice(&header[4..22]);
    // Sequence control: only the fragment number.
    aad.push(header[22] & 0x0F);
    aad.push(0);
    let mut off = 24;
    if fc.to_ds() && fc.from_ds() {
        aad.extend_from_slice(&header[24..30]);
        off = 30;
    }
    let mut priority = 0;
    if qos {
        // QoS control: only the TID.
        priority = header[off] & 0x0F;
        aad.push(priority);
        aad.push(0);
    }
    let mut nonce = [0u8; 13];
    nonce[0] = priority | if fc.is_management() { 0x10 } else { 0 };
    nonce[1..7].copy_from_slice(&header[10..16]);
    let pnb = pn.to_be_bytes();
    nonce[7..13].copy_from_slice(&pnb[2..8]);
    (aad, nonce)
}

/// The MAC header length a CCMP frame protects (HT Control excluded from
/// the AAD but kept in the header); `None` for frames CCMP does not
/// protect (control frames, whose header length is 0) and for frames
/// shorter than their header.
fn protected_header_len(frame: &[u8]) -> Option<usize> {
    let fc = FrameControl::from_bytes([*frame.first()?, *frame.get(1)?]);
    let len = frame::header_len(fc);
    if len == 0 || frame.len() < len { None } else { Some(len) }
}

/// Encrypts an MPDU (`frame` = MAC header + plaintext body) with packet
/// number `pn` and key id `key_id`. Sets the Protected bit.
pub fn ccmp_encrypt(tk: &[u8; 16], frame: &[u8], pn: u64, key_id: u8) -> Option<Vec<u8>> {
    let hlen = protected_header_len(frame)?;
    let mut header = frame[..hlen].to_vec();
    header[1] |= 0x40;
    let (aad, nonce) = aad_and_nonce(&header, pn);
    let mut body = frame[hlen..].to_vec();
    let cipher = Ccm128::new(tk.into());
    let tag = cipher.encrypt_inout_detached(&nonce.into(), &aad, body.as_mut_slice().into()).ok()?;
    let p = pn.to_le_bytes();
    let mut out = Vec::with_capacity(frame.len() + CCMP_OVERHEAD);
    out.extend_from_slice(&header);
    out.extend_from_slice(&[p[0], p[1], 0, 0x20 | (key_id << 6), p[2], p[3], p[4], p[5]]);
    out.extend_from_slice(&body);
    out.extend_from_slice(&tag);
    Some(out)
}

/// The packet number and key id of a CCMP-protected frame (read before
/// decrypting, for replay checks).
pub fn ccmp_header(frame: &[u8]) -> Option<(u64, u8)> {
    let hlen = protected_header_len(frame)?;
    let h = frame.get(hlen..hlen + 8)?;
    if h[3] & 0x20 == 0 {
        return None;
    }
    let pn = u64::from_le_bytes([h[0], h[1], h[4], h[5], h[6], h[7], 0, 0]);
    Some((pn, h[3] >> 6))
}

/// Decrypts a CCMP-protected MPDU. Returns the MAC header (Protected bit
/// cleared) followed by the plaintext body, and the packet number.
pub fn ccmp_decrypt(tk: &[u8; 16], frame: &[u8]) -> Result<(Vec<u8>, u64), CcmpError> {
    let hlen = protected_header_len(frame).ok_or(CcmpError::Malformed)?;
    if frame[1] & 0x40 == 0 || frame.len() < hlen + CCMP_OVERHEAD {
        return Err(CcmpError::Malformed);
    }
    let (pn, _) = ccmp_header(frame).ok_or(CcmpError::Malformed)?;
    let header = &frame[..hlen];
    let (aad, nonce) = aad_and_nonce(header, pn);
    let mut body = frame[hlen + 8..frame.len() - 8].to_vec();
    let tag: &ccm::Tag<U8> = frame[frame.len() - 8..].try_into().map_err(|_| CcmpError::Malformed)?;
    let cipher = Ccm128::new(tk.into());
    cipher
        .decrypt_inout_detached(&nonce.into(), &aad, body.as_mut_slice().into(), tag)
        .map_err(|_| CcmpError::BadMic)?;
    let mut out = Vec::with_capacity(hlen + body.len());
    out.extend_from_slice(header);
    out[1] &= !0x40;
    out.extend_from_slice(&body);
    Ok((out, pn))
}

fn bip_aad(header: &[u8]) -> [u8; 20] {
    let mut aad = [0u8; 20];
    aad[0] = header[0];
    aad[1] = header[1] & !0x38;
    aad[2..20].copy_from_slice(&header[4..22]);
    aad
}

/// Protects a group-addressed management frame with BIP-CMAC-128: appends
/// a Management MIC element carrying `key_id`, `ipn` and the MIC.
pub fn bip_protect(igtk: &[u8; 16], frame: &[u8], key_id: u16, ipn: u64) -> Option<Vec<u8>> {
    if frame.len() < 24 {
        return None;
    }
    let mut out = frame.to_vec();
    out.push(MMIE_ID);
    out.push(16);
    out.extend_from_slice(&key_id.to_le_bytes());
    out.extend_from_slice(&ipn.to_le_bytes()[..6]);
    out.extend_from_slice(&[0u8; 8]);
    let mic = aes_cmac(igtk, &[&bip_aad(&out), &out[24..]]);
    let n = out.len();
    out[n - 8..].copy_from_slice(&mic[..8]);
    Some(out)
}

/// The key id and IPN of a frame's Management MIC element, if it has one.
pub fn bip_mmie(frame: &[u8]) -> Option<(u16, u64)> {
    if frame.len() < 24 + MMIE_LEN {
        return None;
    }
    let m = &frame[frame.len() - MMIE_LEN..];
    if m[0] != MMIE_ID || m[1] != 16 {
        return None;
    }
    let key_id = u16::from_le_bytes([m[2], m[3]]);
    let ipn = u64::from_le_bytes([m[4], m[5], m[6], m[7], m[8], m[9], 0, 0]);
    Some((key_id, ipn))
}

/// Verifies a frame's Management MIC element. Returns the frame without
/// the element.
pub fn bip_verify<'a>(igtk: &[u8; 16], frame: &'a [u8]) -> Option<&'a [u8]> {
    bip_mmie(frame)?;
    let n = frame.len();
    let mut copy = frame.to_vec();
    copy[n - 8..].fill(0);
    let mic = aes_cmac(igtk, &[&bip_aad(&copy), &copy[24..]]);
    if ct_eq(&mic[..8], &frame[n - 8..]) { Some(&frame[..n - MMIE_LEN]) } else { None }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/wlan/ccmp/tests.rs"]
mod tests;
