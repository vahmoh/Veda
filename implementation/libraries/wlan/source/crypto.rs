// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The cryptographic building blocks of IEEE 802.11 security, on top of
//! RustCrypto primitives: the passphrase-to-PSK mapping, the PRF and KDF
//! used to derive keys, EAPOL-Key MICs, AES key wrap and constant-time
//! comparison. CCMP and BIP live in [`crate::ccmp`].

use alloc::vec::Vec;

use aes::Aes128;
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroize;

/// A source of cryptographic randomness (the kernel's generator on
/// Veda; a seeded generator in tests).
pub trait Random {
    fn fill(&mut self, buf: &mut [u8]);
}

/// Compares two byte strings in constant time (for MICs and tags).
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

/// HMAC-SHA1 over the concatenation of `parts`.
pub fn hmac_sha1(key: &[u8], parts: &[&[u8]]) -> [u8; 20] {
    let mut mac = <Hmac<Sha1> as KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
    for p in parts {
        mac.update(p);
    }
    mac.finalize().into_bytes().into()
}

/// HMAC-SHA256 over the concatenation of `parts`.
pub fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
    for p in parts {
        mac.update(p);
    }
    mac.finalize().into_bytes().into()
}

/// AES-128-CMAC (RFC 4493) over the concatenation of `parts`.
pub fn aes_cmac(key: &[u8; 16], parts: &[&[u8]]) -> [u8; 16] {
    let mut mac = <cmac::Cmac<Aes128> as KeyInit>::new_from_slice(key).expect("16-byte key");
    for p in parts {
        mac.update(p);
    }
    mac.finalize().into_bytes().into()
}

/// The WPA passphrase mapping (IEEE 802.11-2020, J.4): PBKDF2-SHA1 with
/// the SSID as salt and 4096 iterations, 256 bits.
pub fn pbkdf2_psk(passphrase: &[u8], ssid: &[u8]) -> [u8; 32] {
    let mut psk = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha1>(passphrase, ssid, 4096, &mut psk);
    psk
}

/// A PSK given directly as 64 hexadecimal digits, of either case, decoded
/// without branches on its digits (it is the network's key).
pub fn psk_from_hex(text: &str) -> Option<[u8; 32]> {
    let mut psk = [0u8; 32];
    if text.len() != 64 || base16ct::mixed::decode(text, &mut psk).is_err() {
        return None;
    }
    Some(psk)
}

/// The IEEE 802.11 PRF (12.7.1.2): `out` is filled with
/// `HMAC-SHA1(K, A || 0 || B || i)` for i = 0, 1, 2, ...
pub fn prf_sha1(key: &[u8], label: &[u8], data: &[u8], out: &mut [u8]) {
    for (i, chunk) in out.chunks_mut(20).enumerate() {
        let block = hmac_sha1(key, &[label, &[0], data, &[i as u8]]);
        chunk.copy_from_slice(&block[..chunk.len()]);
    }
}

/// The IEEE 802.11 KDF (12.7.1.6.2) with SHA-256: `out` (whose length in
/// bits is the KDF length) is filled with
/// `HMAC-SHA256(K, i || Label || Context || Length)`, i = 1, 2, ...
pub fn kdf_sha256(key: &[u8], label: &[u8], context: &[u8], out: &mut [u8]) {
    let bits = (out.len() * 8) as u16;
    for (i, chunk) in out.chunks_mut(32).enumerate() {
        let counter = (i as u16 + 1).to_le_bytes();
        let block = hmac_sha256(key, &[&counter, label, context, &bits.to_le_bytes()]);
        chunk.copy_from_slice(&block[..chunk.len()]);
    }
}

/// AES key wrap (RFC 3394) of `data` (a multiple of 8 bytes, at least 16).
pub fn aes_wrap(kek: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 16 || !data.len().is_multiple_of(8) {
        return None;
    }
    let kw = aes_kw::KwAes128::new(kek.into());
    let mut out = alloc::vec![0u8; data.len() + 8];
    let n = kw.wrap_key(data, &mut out).ok()?.len();
    out.truncate(n);
    Some(out)
}

/// AES key unwrap (RFC 3394); `None` if the integrity check fails.
pub fn aes_unwrap(kek: &[u8; 16], wrapped: &[u8]) -> Option<Vec<u8>> {
    if wrapped.len() < 24 || !wrapped.len().is_multiple_of(8) {
        return None;
    }
    let kw = aes_kw::KwAes128::new(kek.into());
    let mut out = alloc::vec![0u8; wrapped.len() - 8];
    let n = kw.unwrap_key(wrapped, &mut out).ok()?.len();
    out.truncate(n);
    Some(out)
}

/// Which key derivation and integrity algorithms an AKM uses
/// (IEEE 802.11-2020, Table 12-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAlgo {
    /// AKM 00-0F-AC:2 (PSK): PRF-SHA1 key derivation, HMAC-SHA1-128 MIC
    /// (key descriptor version 2).
    Sha1,
    /// AKM 00-0F-AC:6 (PSK-SHA256) and :8 (SAE): KDF-SHA256 key
    /// derivation, AES-128-CMAC MIC (descriptor version 3 / AKM-defined).
    Sha256,
}

/// Pairwise transient key for CCMP-128.
#[derive(Clone)]
pub struct Ptk {
    /// Key confirmation key (EAPOL-Key MICs).
    pub kck: [u8; 16],
    /// Key encryption key (EAPOL-Key key data).
    pub kek: [u8; 16],
    /// Temporal key (CCMP).
    pub tk: [u8; 16],
}

impl Drop for Ptk {
    fn drop(&mut self) {
        self.kck.zeroize();
        self.kek.zeroize();
        self.tk.zeroize();
    }
}

impl core::fmt::Debug for Ptk {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Ptk { .. }")
    }
}

/// Derives the PTK (12.7.1.3): "Pairwise key expansion" over
/// Min(AA,SPA) || Max(AA,SPA) || Min(ANonce,SNonce) || Max(ANonce,SNonce).
pub fn derive_ptk(algo: KeyAlgo, pmk: &[u8], aa: &[u8; 6], spa: &[u8; 6], anonce: &[u8; 32], snonce: &[u8; 32]) -> Ptk {
    let (a1, a2) = if aa < spa { (aa, spa) } else { (spa, aa) };
    let (n1, n2) = if anonce < snonce { (anonce, snonce) } else { (snonce, anonce) };
    let mut data = [0u8; 6 + 6 + 32 + 32];
    data[..6].copy_from_slice(a1);
    data[6..12].copy_from_slice(a2);
    data[12..44].copy_from_slice(n1);
    data[44..].copy_from_slice(n2);
    let mut out = [0u8; 48];
    match algo {
        KeyAlgo::Sha1 => prf_sha1(pmk, b"Pairwise key expansion", &data, &mut out),
        KeyAlgo::Sha256 => kdf_sha256(pmk, b"Pairwise key expansion", &data, &mut out),
    }
    let mut ptk = Ptk { kck: [0; 16], kek: [0; 16], tk: [0; 16] };
    ptk.kck.copy_from_slice(&out[..16]);
    ptk.kek.copy_from_slice(&out[16..32]);
    ptk.tk.copy_from_slice(&out[32..48]);
    out.zeroize();
    ptk
}

/// The MIC of an EAPOL-Key frame (with its MIC field zeroed).
pub fn eapol_mic(algo: KeyAlgo, kck: &[u8; 16], frame: &[u8]) -> [u8; 16] {
    match algo {
        KeyAlgo::Sha1 => {
            let full = hmac_sha1(kck, &[frame]);
            let mut mic = [0u8; 16];
            mic.copy_from_slice(&full[..16]);
            mic
        }
        KeyAlgo::Sha256 => aes_cmac(kck, &[frame]),
    }
}

/// PMKID for a PSK/SAE PMK (12.7.1.3): the first 128 bits of
/// HMAC(PMK, "PMK Name" || AA || SPA).
pub fn pmkid(algo: KeyAlgo, pmk: &[u8], aa: &[u8; 6], spa: &[u8; 6]) -> [u8; 16] {
    let mut out = [0u8; 16];
    match algo {
        KeyAlgo::Sha1 => out.copy_from_slice(&hmac_sha1(pmk, &[b"PMK Name", aa, spa])[..16]),
        KeyAlgo::Sha256 => out.copy_from_slice(&hmac_sha256(pmk, &[b"PMK Name", aa, spa])[..16]),
    }
    out
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/wlan/crypto/tests.rs"]
pub(crate) mod tests;
