// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! RSA signature verification (RFC 8017): RSASSA-PKCS1-v1_5 and RSASSA-PSS.
//!
//! Verification only involves public values (the key, the message and the
//! signature), so the arithmetic need not be constant-time; it uses
//! `crypto-bigint`'s heap-allocated integers. The rules are those of *ring*,
//! which webpki and rustls normally use:
//!
//! * the modulus has 2048 to 8192 bits and is odd; the public exponent is
//!   odd and between 3 and 2^33 - 1;
//! * the signature is exactly as long as the modulus and smaller than it;
//! * PKCS#1 v1.5 encodings are compared in full (DigestInfo with explicit
//!   NULL parameters);
//! * PSS uses MGF1 with the message hash and a salt as long as the hash,
//!   as TLS 1.3 requires (RFC 8446 section 4.2.3).

use alloc::vec::Vec;
use core::cmp::Ordering;
use core::ops::RangeInclusive;

use crypto_bigint::modular::{BoxedMontyForm, BoxedMontyParams};
use crypto_bigint::{BoxedUint, Odd};
use subtle::ConstantTimeEq;

use super::sign_verify::MessageHash;

/// Modulus sizes accepted for signatures (bits).
pub(crate) const MODULUS_BITS: RangeInclusive<u32> = 2048..=8192;
/// The public exponent must be below 2^33.
const MAX_EXPONENT_BITS: u32 = 33;

/// An RSA signature scheme's padding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Padding {
    /// EMSA-PKCS1-v1_5.
    Pkcs1,
    /// EMSA-PSS with MGF1 and a salt as long as the hash.
    Pss,
}

/// Whether `signature` is a valid signature of `message` by the RSA key
/// `public_key` (a DER RSAPublicKey).
pub(crate) fn verify(public_key: &[u8], message: &[u8], signature: &[u8], padding: Padding, hash: MessageHash) -> bool {
    verify_with_sizes(public_key, message, signature, padding, hash, MODULUS_BITS)
}

fn verify_with_sizes(
    public_key: &[u8],
    message: &[u8],
    signature: &[u8],
    padding: Padding,
    hash: MessageHash,
    sizes: RangeInclusive<u32>,
) -> bool {
    let Some(key) = PublicKey::from_der(public_key, sizes) else { return false };
    let Some(encoded) = key.open(signature) else { return false };
    let digest = hash.digest(&[message]);
    match padding {
        Padding::Pkcs1 => pkcs1_matches(&encoded, hash, digest.as_ref()),
        Padding::Pss => pss_matches(&encoded, key.bits - 1, hash, digest.as_ref()),
    }
}

/// An RSA public key.
struct PublicKey {
    n: Odd<BoxedUint>,
    e: BoxedUint,
    e_bits: u32,
    /// The modulus length in bytes (`k` in RFC 8017).
    len: usize,
    /// The modulus length in bits.
    bits: u32,
}

impl PublicKey {
    /// Parses an RSAPublicKey (RFC 8017 appendix A.1.1) with a modulus of
    /// `sizes` bits.
    fn from_der(der: &[u8], sizes: RangeInclusive<u32>) -> Option<PublicKey> {
        let (key, rest) = der_element(der, TAG_SEQUENCE)?;
        let (n, key) = der_element(key, TAG_INTEGER)?;
        let (e, key) = der_element(key, TAG_INTEGER)?;
        if !rest.is_empty() || !key.is_empty() {
            return None;
        }
        let (n, e) = (positive_integer(n)?, positive_integer(e)?);

        // The first byte of a positive integer's magnitude is not zero.
        let bits = u32::try_from(n.len()).ok()?.checked_mul(8)? - n[0].leading_zeros();
        if !sizes.contains(&bits) || e.len() > 8 {
            return None;
        }
        let e = e.iter().fold(0u64, |acc, &b| (acc << 8) | u64::from(b));
        let e_bits = 64 - e.leading_zeros();
        if e < 3 || e & 1 == 0 || e_bits > MAX_EXPONENT_BITS {
            return None;
        }
        let modulus = BoxedUint::from_be_slice(n, bits).ok()?;
        Some(PublicKey { n: Odd::new(modulus).into_option()?, e: BoxedUint::from(e), e_bits, len: n.len(), bits })
    }

    /// RSAVP1 and I2OSP: the encoded message `signature^e mod n`, as many
    /// bytes long as the modulus, or `None` if `signature` is not a
    /// signature representative.
    fn open(&self, signature: &[u8]) -> Option<Vec<u8>> {
        if signature.len() != self.len {
            return None;
        }
        let s = BoxedUint::from_be_slice(signature, self.n.bits_precision()).ok()?;
        if s.cmp(self.n.as_ref()) != Ordering::Less {
            return None;
        }
        let params = BoxedMontyParams::new_vartime(self.n.clone());
        let m = BoxedMontyForm::new(s, &params).pow_bounded_exp(&self.e, self.e_bits).retrieve();
        // `m` < n has at most `len` significant bytes.
        let bytes = m.to_be_bytes();
        Some(bytes.get(bytes.len().checked_sub(self.len)?..)?.to_vec())
    }
}

/// EMSA-PKCS1-v1_5 (RFC 8017 section 9.2): whether `encoded` is
/// `00 01 FF..FF 00 DigestInfo(digest)`.
fn pkcs1_matches(encoded: &[u8], hash: MessageHash, digest: &[u8]) -> bool {
    let prefix = hash.digest_info_prefix();
    let t_len = prefix.len() + digest.len();
    // At least 8 bytes of padding.
    if encoded.len() < t_len + 11 {
        return false;
    }
    let mut expected = Vec::with_capacity(encoded.len());
    expected.extend_from_slice(&[0x00, 0x01]);
    expected.resize(encoded.len() - t_len - 1, 0xff);
    expected.push(0x00);
    expected.extend_from_slice(prefix);
    expected.extend_from_slice(digest);
    expected.ct_eq(encoded).into()
}

/// EMSA-PSS-VERIFY (RFC 8017 section 9.1.2) with MGF1 over `hash` and a salt
/// as long as the hash. `encoded` is the modulus-length octet string; the
/// encoded message is its last `ceil(em_bits / 8)` bytes.
fn pss_matches(encoded: &[u8], em_bits: u32, hash: MessageHash, m_hash: &[u8]) -> bool {
    let em_len = em_bits.div_ceil(8) as usize;
    let Some(extra) = encoded.len().checked_sub(em_len) else { return false };
    let (zeros, em) = encoded.split_at(extra);
    if zeros.iter().any(|&b| b != 0) {
        return false;
    }
    let h_len = hash.len();
    let s_len = h_len;
    if em_len < h_len + s_len + 2 || em[em_len - 1] != 0xbc {
        return false;
    }
    let (masked_db, rest) = em.split_at(em_len - h_len - 1);
    let h = &rest[..h_len];
    // The bits of the first byte above `em_bits` must be zero.
    let top_mask = 0xffu8 >> (8 * em_len - em_bits as usize);
    if masked_db[0] & !top_mask != 0 {
        return false;
    }
    let mut db = masked_db.to_vec();
    mgf1_xor(hash, h, &mut db);
    db[0] &= top_mask;
    // DB = PS (zeros) || 0x01 || salt.
    let ps_len = em_len - h_len - s_len - 2;
    if db[..ps_len].iter().any(|&b| b != 0) || db[ps_len] != 0x01 {
        return false;
    }
    let salt = &db[ps_len + 1..];
    let expected = hash.digest(&[&[0u8; 8], m_hash, salt]);
    expected.as_ref().ct_eq(h).into()
}

/// XORs `out` with MGF1(`seed`) (RFC 8017 appendix B.2.1).
fn mgf1_xor(hash: MessageHash, seed: &[u8], out: &mut [u8]) {
    for (counter, chunk) in out.chunks_mut(hash.len()).enumerate() {
        let mask = hash.digest(&[seed, &(counter as u32).to_be_bytes()]);
        for (o, m) in chunk.iter_mut().zip(mask.as_ref()) {
            *o ^= m;
        }
    }
}

const TAG_INTEGER: u8 = 0x02;
const TAG_SEQUENCE: u8 = 0x30;

/// Splits a DER element with tag `tag` off the front of `input`: its
/// contents and what follows. Lengths must be minimally encoded and at
/// most 65535.
fn der_element(input: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (&t, rest) = input.split_first()?;
    let (&first, rest) = rest.split_first()?;
    if t != tag {
        return None;
    }
    let (len, rest) = match first {
        0x00..=0x7f => (usize::from(first), rest),
        0x81 => {
            let (&len, rest) = rest.split_first()?;
            (len >= 0x80).then_some((usize::from(len), rest))?
        }
        0x82 => {
            let (len, rest) = rest.split_first_chunk::<2>()?;
            let len = usize::from(u16::from_be_bytes(*len));
            (len >= 0x100).then_some((len, rest))?
        }
        _ => return None,
    };
    (len <= rest.len()).then(|| rest.split_at(len))
}

/// The magnitude of a DER INTEGER that must be positive (minimal encoding,
/// no sign bit, not zero).
fn positive_integer(contents: &[u8]) -> Option<&[u8]> {
    match contents {
        [first, ..] if first & 0x80 != 0 => None,
        [0, second, ..] if second & 0x80 != 0 => Some(&contents[1..]),
        [0, ..] => None,
        [_, ..] => Some(contents),
        [] => None,
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/libraries/tls/provider/rsa/tests.rs"]
mod tests;
