// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Record protection: AES-128-GCM, AES-256-GCM and ChaCha20-Poly1305 for
//! TLS 1.3 (RFC 8446 section 5.2) and TLS 1.2 (RFC 5288, RFC 7905).
//!
//! In both versions the nonce is the connection's IV XORed with the record
//! sequence number. TLS 1.2 GCM records also carry the last 8 bytes of that
//! nonce ("explicit nonce") in front of the ciphertext; the receiver uses
//! whatever the sender put there.

use alloc::boxed::Box;

use aes_gcm::aead::AeadInOut;
use aes_gcm::{Aes128Gcm, Aes256Gcm, KeyInit};
use chacha20poly1305::ChaCha20Poly1305;
use rustls::crypto::cipher::{
    AeadKey, InboundOpaqueMessage, InboundPlainMessage, Iv, KeyBlockShape, MessageDecrypter, MessageEncrypter,
    NONCE_LEN, Nonce, OutboundOpaqueMessage, OutboundPlainMessage, PrefixedPayload, Tls12AeadAlgorithm,
    Tls13AeadAlgorithm, UnsupportedOperationError, make_tls12_aad, make_tls13_aad,
};
use rustls::{ConnectionTrafficSecrets, ContentType, Error, ProtocolVersion};

/// Length of the authentication tag of every supported AEAD.
const TAG_LEN: usize = 16;
/// Length of the explicit nonce in TLS 1.2 GCM records.
const GCM_EXPLICIT_NONCE_LEN: usize = 8;
/// Largest plaintext of a record (2^14 bytes).
const MAX_FRAGMENT_LEN: usize = 16384;

/// An AEAD algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Algorithm {
    Aes128Gcm,
    Aes256Gcm,
    ChaCha20Poly1305,
}

impl Algorithm {
    const fn key_len(self) -> usize {
        match self {
            Algorithm::Aes128Gcm => 16,
            Algorithm::Aes256Gcm | Algorithm::ChaCha20Poly1305 => 32,
        }
    }

    /// The traffic secrets in rustls' exportable form.
    fn secrets(self, key: AeadKey, iv: Iv) -> ConnectionTrafficSecrets {
        match self {
            Algorithm::Aes128Gcm => ConnectionTrafficSecrets::Aes128Gcm { key, iv },
            Algorithm::Aes256Gcm => ConnectionTrafficSecrets::Aes256Gcm { key, iv },
            Algorithm::ChaCha20Poly1305 => ConnectionTrafficSecrets::Chacha20Poly1305 { key, iv },
        }
    }
}

/// A keyed AEAD cipher (always boxed whole, so the variants' sizes do not
/// matter).
#[allow(clippy::large_enum_variant)]
enum Cipher {
    Aes128Gcm(Aes128Gcm),
    Aes256Gcm(Aes256Gcm),
    ChaCha20Poly1305(ChaCha20Poly1305),
}

impl Cipher {
    /// The cipher for `key`, or `None` if the key has the wrong length.
    fn new(algorithm: Algorithm, key: &[u8]) -> Option<Box<Cipher>> {
        let cipher = match algorithm {
            Algorithm::Aes128Gcm => Cipher::Aes128Gcm(Aes128Gcm::new_from_slice(key).ok()?),
            Algorithm::Aes256Gcm => Cipher::Aes256Gcm(Aes256Gcm::new_from_slice(key).ok()?),
            Algorithm::ChaCha20Poly1305 => Cipher::ChaCha20Poly1305(ChaCha20Poly1305::new_from_slice(key).ok()?),
        };
        Some(Box::new(cipher))
    }

    /// Encrypts `data` in place and returns the tag.
    fn seal(&self, nonce: [u8; NONCE_LEN], aad: &[u8], data: &mut [u8]) -> Result<[u8; TAG_LEN], Error> {
        let tag = match self {
            Cipher::Aes128Gcm(c) => c.encrypt_inout_detached(&nonce.into(), aad, data.into()),
            Cipher::Aes256Gcm(c) => c.encrypt_inout_detached(&nonce.into(), aad, data.into()),
            Cipher::ChaCha20Poly1305(c) => c.encrypt_inout_detached(&nonce.into(), aad, data.into()),
        };
        tag.map(Into::into).map_err(|_| Error::EncryptError)
    }

    /// Checks `tag` and decrypts `data` in place.
    fn open(&self, nonce: [u8; NONCE_LEN], aad: &[u8], data: &mut [u8], tag: [u8; TAG_LEN]) -> Result<(), Error> {
        let tag = tag.into();
        let result = match self {
            Cipher::Aes128Gcm(c) => c.decrypt_inout_detached(&nonce.into(), aad, data.into(), &tag),
            Cipher::Aes256Gcm(c) => c.decrypt_inout_detached(&nonce.into(), aad, data.into(), &tag),
            Cipher::ChaCha20Poly1305(c) => c.decrypt_inout_detached(&nonce.into(), aad, data.into(), &tag),
        };
        result.map_err(|_| Error::DecryptError)
    }
}

/// Splits the trailing tag off a ciphertext.
fn split_tag(payload: &mut [u8]) -> Option<(&mut [u8], [u8; TAG_LEN])> {
    let at = payload.len().checked_sub(TAG_LEN)?;
    let (data, tag) = payload.split_at_mut(at);
    Some((data, tag.try_into().ok()?))
}

/// A cipher that fails every operation: what an encrypter or decrypter
/// gets if rustls ever handed over a key of the wrong length.
fn cipher_or_fail(cipher: &Option<Box<Cipher>>) -> Result<&Cipher, Error> {
    cipher.as_deref().ok_or(Error::General("invalid AEAD key length".into()))
}

/// A TLS 1.3 AEAD algorithm.
pub(crate) struct Tls13Aead(pub(crate) Algorithm);

impl Tls13AeadAlgorithm for Tls13Aead {
    fn encrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageEncrypter> {
        Box::new(Tls13Encrypter { cipher: Cipher::new(self.0, key.as_ref()), iv })
    }

    fn decrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageDecrypter> {
        Box::new(Tls13Decrypter { cipher: Cipher::new(self.0, key.as_ref()), iv })
    }

    fn key_len(&self) -> usize {
        self.0.key_len()
    }

    fn extract_keys(&self, key: AeadKey, iv: Iv) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        Ok(self.0.secrets(key, iv))
    }
}

struct Tls13Encrypter {
    cipher: Option<Box<Cipher>>,
    iv: Iv,
}

impl MessageEncrypter for Tls13Encrypter {
    fn encrypt(&mut self, msg: OutboundPlainMessage<'_>, seq: u64) -> Result<OutboundOpaqueMessage, Error> {
        let cipher = cipher_or_fail(&self.cipher)?;
        // TLSInnerPlaintext: the content, then its real type.
        let total_len = self.encrypted_payload_len(msg.payload.len());
        let mut payload = PrefixedPayload::with_capacity(total_len);
        payload.extend_from_chunks(&msg.payload);
        payload.extend_from_slice(&msg.typ.to_array());
        let tag = cipher.seal(Nonce::new(&self.iv, seq).0, &make_tls13_aad(total_len), payload.as_mut())?;
        payload.extend_from_slice(&tag);
        // Every protected TLS 1.3 record looks like TLS 1.2 application data.
        Ok(OutboundOpaqueMessage::new(ContentType::ApplicationData, ProtocolVersion::TLSv1_2, payload))
    }

    fn encrypted_payload_len(&self, payload_len: usize) -> usize {
        payload_len + 1 + TAG_LEN
    }
}

struct Tls13Decrypter {
    cipher: Option<Box<Cipher>>,
    iv: Iv,
}

impl MessageDecrypter for Tls13Decrypter {
    fn decrypt<'a>(&mut self, mut msg: InboundOpaqueMessage<'a>, seq: u64) -> Result<InboundPlainMessage<'a>, Error> {
        let cipher = cipher_or_fail(&self.cipher)?;
        let aad = make_tls13_aad(msg.payload.len());
        let (data, tag) = split_tag(&mut msg.payload).ok_or(Error::DecryptError)?;
        cipher.open(Nonce::new(&self.iv, seq).0, &aad, data, tag)?;
        let plain_len = data.len();
        msg.payload.truncate(plain_len);
        // Strips the padding and recovers the real content type.
        msg.into_tls13_unpadded_message()
    }
}

/// A TLS 1.2 AEAD algorithm.
pub(crate) struct Tls12Aead(pub(crate) Algorithm);

impl Tls12Aead {
    fn is_gcm(&self) -> bool {
        self.0 != Algorithm::ChaCha20Poly1305
    }

    /// The full 12-byte starting IV: for GCM the 4-byte salt from the key
    /// block plus 8 more bytes of the key block (an unpredictable start for
    /// the explicit nonces), for ChaCha20-Poly1305 the 12-byte IV itself.
    fn full_iv(&self, iv: &[u8], extra: &[u8]) -> Option<Iv> {
        let mut full = [0u8; NONCE_LEN];
        if self.is_gcm() {
            if iv.len() + extra.len() != NONCE_LEN {
                return None;
            }
            full[..iv.len()].copy_from_slice(iv);
            full[iv.len()..].copy_from_slice(extra);
        } else {
            full.copy_from_slice(iv.get(..NONCE_LEN)?);
        }
        Some(Iv::from(full))
    }
}

impl Tls12AeadAlgorithm for Tls12Aead {
    fn encrypter(&self, key: AeadKey, iv: &[u8], extra: &[u8]) -> Box<dyn MessageEncrypter> {
        let iv = self.full_iv(iv, extra);
        let cipher = Cipher::new(self.0, key.as_ref()).filter(|_| iv.is_some());
        Box::new(Tls12Encrypter { cipher, iv: iv.unwrap_or_default(), gcm: self.is_gcm() })
    }

    fn decrypter(&self, key: AeadKey, iv: &[u8]) -> Box<dyn MessageDecrypter> {
        let mut salt = [0u8; NONCE_LEN];
        let valid_iv = if self.is_gcm() { iv.len() == 4 } else { iv.len() == NONCE_LEN };
        if valid_iv {
            salt[..iv.len()].copy_from_slice(iv);
        }
        let cipher = Cipher::new(self.0, key.as_ref()).filter(|_| valid_iv);
        Box::new(Tls12Decrypter { cipher, salt, gcm: self.is_gcm() })
    }

    fn key_block_shape(&self) -> KeyBlockShape {
        if self.is_gcm() {
            KeyBlockShape { enc_key_len: self.0.key_len(), fixed_iv_len: 4, explicit_nonce_len: GCM_EXPLICIT_NONCE_LEN }
        } else {
            KeyBlockShape { enc_key_len: self.0.key_len(), fixed_iv_len: NONCE_LEN, explicit_nonce_len: 0 }
        }
    }

    fn extract_keys(
        &self,
        key: AeadKey,
        iv: &[u8],
        explicit: &[u8],
    ) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        let iv = self.full_iv(iv, explicit).ok_or(UnsupportedOperationError)?;
        Ok(self.0.secrets(key, iv))
    }
}

struct Tls12Encrypter {
    cipher: Option<Box<Cipher>>,
    iv: Iv,
    gcm: bool,
}

impl MessageEncrypter for Tls12Encrypter {
    fn encrypt(&mut self, msg: OutboundPlainMessage<'_>, seq: u64) -> Result<OutboundOpaqueMessage, Error> {
        let cipher = cipher_or_fail(&self.cipher)?;
        let nonce = Nonce::new(&self.iv, seq).0;
        let aad = make_tls12_aad(seq, msg.typ, msg.version, msg.payload.len());
        let mut payload = PrefixedPayload::with_capacity(self.encrypted_payload_len(msg.payload.len()));
        let start = if self.gcm {
            payload.extend_from_slice(&nonce[4..]);
            GCM_EXPLICIT_NONCE_LEN
        } else {
            0
        };
        payload.extend_from_chunks(&msg.payload);
        let tag = cipher.seal(nonce, &aad, &mut payload.as_mut()[start..])?;
        payload.extend_from_slice(&tag);
        Ok(OutboundOpaqueMessage::new(msg.typ, msg.version, payload))
    }

    fn encrypted_payload_len(&self, payload_len: usize) -> usize {
        payload_len + if self.gcm { GCM_EXPLICIT_NONCE_LEN } else { 0 } + TAG_LEN
    }
}

struct Tls12Decrypter {
    cipher: Option<Box<Cipher>>,
    /// GCM: the 4-byte salt (the rest of the nonce comes with each record);
    /// ChaCha20-Poly1305: the IV.
    salt: [u8; NONCE_LEN],
    gcm: bool,
}

impl MessageDecrypter for Tls12Decrypter {
    fn decrypt<'a>(&mut self, mut msg: InboundOpaqueMessage<'a>, seq: u64) -> Result<InboundPlainMessage<'a>, Error> {
        let cipher = cipher_or_fail(&self.cipher)?;
        let explicit_len = if self.gcm { GCM_EXPLICIT_NONCE_LEN } else { 0 };
        if msg.payload.len() < explicit_len + TAG_LEN {
            return Err(Error::DecryptError);
        }
        let plain_len = msg.payload.len() - explicit_len - TAG_LEN;
        if plain_len > MAX_FRAGMENT_LEN {
            return Err(Error::PeerSentOversizedRecord);
        }
        let nonce = if self.gcm {
            let mut nonce = self.salt;
            nonce[4..].copy_from_slice(&msg.payload[..GCM_EXPLICIT_NONCE_LEN]);
            nonce
        } else {
            Nonce::new(&Iv::from(self.salt), seq).0
        };
        let aad = make_tls12_aad(seq, msg.typ, msg.version, plain_len);
        let (data, tag) = split_tag(&mut msg.payload[explicit_len..]).ok_or(Error::DecryptError)?;
        cipher.open(nonce, &aad, data, tag)?;
        Ok(msg.into_plain_message_range(explicit_len..explicit_len + plain_len))
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/libraries/tls/provider/aead/tests.rs"]
mod tests;
