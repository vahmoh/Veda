// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Signature verification for certificates (through webpki) and for the
//! handshake (CertificateVerify in TLS 1.3, ServerKeyExchange in TLS 1.2):
//! ECDSA on P-256 and P-384, Ed25519, RSA PKCS#1 v1.5 and RSA-PSS.
//!
//! The algorithm set and its mapping to TLS signature schemes is the one
//! rustls uses with *ring*.

use core::fmt;

use p256::ecdsa::signature::hazmat::PrehashVerifier;
use rustls::SignatureScheme;
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{AlgorithmIdentifier, InvalidSignature, SignatureVerificationAlgorithm, alg_id};
use sha2::{Digest, Sha256, Sha384, Sha512};

use super::rsa::{self, Padding};

/// A hash function for signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MessageHash {
    Sha256,
    Sha384,
    Sha512,
}

/// A hash value of up to 64 bytes.
pub(crate) struct HashValue {
    bytes: [u8; 64],
    len: usize,
}

impl AsRef<[u8]> for HashValue {
    fn as_ref(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl MessageHash {
    pub(crate) const fn len(self) -> usize {
        match self {
            MessageHash::Sha256 => 32,
            MessageHash::Sha384 => 48,
            MessageHash::Sha512 => 64,
        }
    }

    /// The hash of the concatenation of `parts`.
    pub(crate) fn digest(self, parts: &[&[u8]]) -> HashValue {
        fn run<D: Digest>(parts: &[&[u8]], out: &mut [u8]) {
            let mut d = D::new();
            for part in parts {
                d.update(part);
            }
            out.copy_from_slice(&d.finalize());
        }
        let mut value = HashValue { bytes: [0; 64], len: self.len() };
        let out = &mut value.bytes[..self.len()];
        match self {
            MessageHash::Sha256 => run::<Sha256>(parts, out),
            MessageHash::Sha384 => run::<Sha384>(parts, out),
            MessageHash::Sha512 => run::<Sha512>(parts, out),
        }
        value
    }

    /// The DER DigestInfo prefix for PKCS#1 v1.5 signatures (RFC 8017
    /// section 9.2, note 1): the hash's AlgorithmIdentifier, then the
    /// OCTET STRING header of the hash value.
    pub(crate) const fn digest_info_prefix(self) -> &'static [u8] {
        match self {
            MessageHash::Sha256 => &[
                0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00,
                0x04, 0x20,
            ],
            MessageHash::Sha384 => &[
                0x30, 0x41, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02, 0x05, 0x00,
                0x04, 0x30,
            ],
            MessageHash::Sha512 => &[
                0x30, 0x51, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03, 0x05, 0x00,
                0x04, 0x40,
            ],
        }
    }
}

/// How a signature algorithm checks a signature.
#[derive(Debug, Clone, Copy)]
enum Kind {
    EcdsaP256(MessageHash),
    EcdsaP384(MessageHash),
    Ed25519,
    Rsa(Padding, MessageHash),
}

/// A signature verification algorithm for webpki and rustls.
struct Algorithm {
    name: &'static str,
    public_key: AlgorithmIdentifier,
    signature: AlgorithmIdentifier,
    kind: Kind,
}

impl fmt::Debug for Algorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

impl SignatureVerificationAlgorithm for Algorithm {
    fn verify_signature(&self, public_key: &[u8], message: &[u8], signature: &[u8]) -> Result<(), InvalidSignature> {
        let valid = match self.kind {
            Kind::EcdsaP256(hash) => ecdsa_p256(public_key, hash.digest(&[message]).as_ref(), signature),
            Kind::EcdsaP384(hash) => ecdsa_p384(public_key, hash.digest(&[message]).as_ref(), signature),
            Kind::Ed25519 => ed25519(public_key, message, signature),
            Kind::Rsa(padding, hash) => rsa::verify(public_key, message, signature, padding, hash),
        };
        if valid { Ok(()) } else { Err(InvalidSignature) }
    }

    fn public_key_alg_id(&self) -> AlgorithmIdentifier {
        self.public_key
    }

    fn signature_alg_id(&self) -> AlgorithmIdentifier {
        self.signature
    }
}

/// Whether `point` is an uncompressed SEC1 point for coordinates of
/// `field_len` bytes (the only form certificates and TLS use).
fn is_uncompressed(point: &[u8], field_len: usize) -> bool {
    point.len() == 1 + 2 * field_len && point[0] == 0x04
}

fn ecdsa_p256(public_key: &[u8], prehash: &[u8], signature: &[u8]) -> bool {
    use p256::ecdsa::{Signature, VerifyingKey};
    if !is_uncompressed(public_key, 32) {
        return false;
    }
    let (Ok(key), Ok(signature)) = (VerifyingKey::from_sec1_bytes(public_key), Signature::from_der(signature)) else {
        return false;
    };
    key.verify_prehash(prehash, &signature).is_ok()
}

fn ecdsa_p384(public_key: &[u8], prehash: &[u8], signature: &[u8]) -> bool {
    use p384::ecdsa::{Signature, VerifyingKey};
    if !is_uncompressed(public_key, 48) {
        return false;
    }
    let (Ok(key), Ok(signature)) = (VerifyingKey::from_sec1_bytes(public_key), Signature::from_der(signature)) else {
        return false;
    };
    key.verify_prehash(prehash, &signature).is_ok()
}

fn ed25519(public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    let (Ok(public_key), Ok(signature)) = (<&[u8; 32]>::try_from(public_key), <&[u8; 64]>::try_from(signature)) else {
        return false;
    };
    let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(public_key) else { return false };
    // Strict: also rejects small-order keys and signature points.
    key.verify_strict(message, &ed25519_dalek::Signature::from_bytes(signature)).is_ok()
}

const fn algorithm(
    name: &'static str,
    public_key: AlgorithmIdentifier,
    signature: AlgorithmIdentifier,
    kind: Kind,
) -> Algorithm {
    Algorithm { name, public_key, signature, kind }
}

static ECDSA_P256_SHA256: Algorithm =
    algorithm("ECDSA_P256_SHA256", alg_id::ECDSA_P256, alg_id::ECDSA_SHA256, Kind::EcdsaP256(MessageHash::Sha256));
static ECDSA_P256_SHA384: Algorithm =
    algorithm("ECDSA_P256_SHA384", alg_id::ECDSA_P256, alg_id::ECDSA_SHA384, Kind::EcdsaP256(MessageHash::Sha384));
static ECDSA_P384_SHA256: Algorithm =
    algorithm("ECDSA_P384_SHA256", alg_id::ECDSA_P384, alg_id::ECDSA_SHA256, Kind::EcdsaP384(MessageHash::Sha256));
static ECDSA_P384_SHA384: Algorithm =
    algorithm("ECDSA_P384_SHA384", alg_id::ECDSA_P384, alg_id::ECDSA_SHA384, Kind::EcdsaP384(MessageHash::Sha384));
static ED25519: Algorithm = algorithm("ED25519", alg_id::ED25519, alg_id::ED25519, Kind::Ed25519);

const fn rsa_pkcs1(name: &'static str, signature: AlgorithmIdentifier, hash: MessageHash) -> Algorithm {
    algorithm(name, alg_id::RSA_ENCRYPTION, signature, Kind::Rsa(Padding::Pkcs1, hash))
}

static RSA_PKCS1_SHA256: Algorithm = rsa_pkcs1("RSA_PKCS1_SHA256", alg_id::RSA_PKCS1_SHA256, MessageHash::Sha256);
static RSA_PKCS1_SHA384: Algorithm = rsa_pkcs1("RSA_PKCS1_SHA384", alg_id::RSA_PKCS1_SHA384, MessageHash::Sha384);
static RSA_PKCS1_SHA512: Algorithm = rsa_pkcs1("RSA_PKCS1_SHA512", alg_id::RSA_PKCS1_SHA512, MessageHash::Sha512);

// RFC 4055 requires NULL parameters in these AlgorithmIdentifiers, but also
// that implementations accept them absent (as some certificates have them).
static RSA_PKCS1_SHA256_ABSENT_PARAMS: Algorithm = rsa_pkcs1(
    "RSA_PKCS1_SHA256_ABSENT_PARAMS",
    AlgorithmIdentifier::from_slice(&[0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b]),
    MessageHash::Sha256,
);
static RSA_PKCS1_SHA384_ABSENT_PARAMS: Algorithm = rsa_pkcs1(
    "RSA_PKCS1_SHA384_ABSENT_PARAMS",
    AlgorithmIdentifier::from_slice(&[0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c]),
    MessageHash::Sha384,
);
static RSA_PKCS1_SHA512_ABSENT_PARAMS: Algorithm = rsa_pkcs1(
    "RSA_PKCS1_SHA512_ABSENT_PARAMS",
    AlgorithmIdentifier::from_slice(&[0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d]),
    MessageHash::Sha512,
);

// RSA-PSS with an rsaEncryption key ("rsae" in TLS 1.3).
static RSA_PSS_SHA256: Algorithm = algorithm(
    "RSA_PSS_SHA256",
    alg_id::RSA_ENCRYPTION,
    alg_id::RSA_PSS_SHA256,
    Kind::Rsa(Padding::Pss, MessageHash::Sha256),
);
static RSA_PSS_SHA384: Algorithm = algorithm(
    "RSA_PSS_SHA384",
    alg_id::RSA_ENCRYPTION,
    alg_id::RSA_PSS_SHA384,
    Kind::Rsa(Padding::Pss, MessageHash::Sha384),
);
static RSA_PSS_SHA512: Algorithm = algorithm(
    "RSA_PSS_SHA512",
    alg_id::RSA_ENCRYPTION,
    alg_id::RSA_PSS_SHA512,
    Kind::Rsa(Padding::Pss, MessageHash::Sha512),
);

/// Every algorithm, and the TLS signature schemes they implement (in order
/// of preference, which is what the client advertises).
pub(crate) static SUPPORTED_ALGORITHMS: WebPkiSupportedAlgorithms = WebPkiSupportedAlgorithms {
    all: &[
        &ECDSA_P256_SHA256,
        &ECDSA_P256_SHA384,
        &ECDSA_P384_SHA256,
        &ECDSA_P384_SHA384,
        &ED25519,
        &RSA_PSS_SHA256,
        &RSA_PSS_SHA384,
        &RSA_PSS_SHA512,
        &RSA_PKCS1_SHA256,
        &RSA_PKCS1_SHA384,
        &RSA_PKCS1_SHA512,
        &RSA_PKCS1_SHA256_ABSENT_PARAMS,
        &RSA_PKCS1_SHA384_ABSENT_PARAMS,
        &RSA_PKCS1_SHA512_ABSENT_PARAMS,
    ],
    mapping: &[
        // TLS 1.3 fixes the curve by the scheme and uses only the first
        // entry; TLS 1.2 tries them all.
        (SignatureScheme::ECDSA_NISTP384_SHA384, &[&ECDSA_P384_SHA384, &ECDSA_P256_SHA384]),
        (SignatureScheme::ECDSA_NISTP256_SHA256, &[&ECDSA_P256_SHA256, &ECDSA_P384_SHA256]),
        (SignatureScheme::ED25519, &[&ED25519]),
        (SignatureScheme::RSA_PSS_SHA512, &[&RSA_PSS_SHA512]),
        (SignatureScheme::RSA_PSS_SHA384, &[&RSA_PSS_SHA384]),
        (SignatureScheme::RSA_PSS_SHA256, &[&RSA_PSS_SHA256]),
        (SignatureScheme::RSA_PKCS1_SHA512, &[&RSA_PKCS1_SHA512]),
        (SignatureScheme::RSA_PKCS1_SHA384, &[&RSA_PKCS1_SHA384]),
        (SignatureScheme::RSA_PKCS1_SHA256, &[&RSA_PKCS1_SHA256]),
    ],
};

#[cfg(test)]
#[path = "../../../../../verification/unit/libraries/tls/provider/sign_verify/tests.rs"]
mod tests;
