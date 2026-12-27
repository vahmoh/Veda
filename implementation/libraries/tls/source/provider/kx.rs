// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Ephemeral key exchange: X25519 (RFC 7748), secp256r1 and secp384r1
//! (ECDH with uncompressed points, RFC 8446 section 4.2.8.2).
//!
//! Secrets come from the [`RandomSource`](super::RandomSource) the group
//! belongs to and are zeroed when the exchange ends. Peer keys are checked:
//! X25519 results that do not depend on our secret (low-order points) and
//! NIST points that are not on the curve are rejected.

use alloc::boxed::Box;
use core::fmt;

use p256::elliptic_curve::sec1::ToSec1Point;
use rustls::crypto::{ActiveKeyExchange, GetRandomFailed, SharedSecret, SupportedKxGroup};
use rustls::ffdhe_groups::FfdheGroup;
use rustls::{Error, NamedGroup, PeerMisbehaved};
use zeroize::Zeroizing;

/// The key exchange groups, in order of preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    X25519,
    Secp256r1,
    Secp384r1,
}

impl Group {
    pub(crate) const ALL: [Group; 3] = [Group::X25519, Group::Secp256r1, Group::Secp384r1];

    fn name(self) -> NamedGroup {
        match self {
            Group::X25519 => NamedGroup::X25519,
            Group::Secp256r1 => NamedGroup::secp256r1,
            Group::Secp384r1 => NamedGroup::secp384r1,
        }
    }
}

/// A key exchange group whose secrets come from `fill`.
pub(crate) struct KxGroup {
    group: Group,
    fill: fn(&mut [u8]),
}

impl KxGroup {
    pub(crate) const fn new(group: Group, fill: fn(&mut [u8])) -> KxGroup {
        KxGroup { group, fill }
    }
}

impl fmt::Debug for KxGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.group)
    }
}

/// How many random scalars to try before giving up on a NIST curve secret
/// (each attempt fails with probability below 2^-32).
const SCALAR_ATTEMPTS: usize = 8;

impl SupportedKxGroup for KxGroup {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        Ok(match self.group {
            Group::X25519 => {
                let mut seed = Zeroizing::new([0u8; 32]);
                (self.fill)(seed.as_mut());
                let secret = x25519_dalek::StaticSecret::from(*seed);
                let public = x25519_dalek::PublicKey::from(&secret).to_bytes();
                Box::new(X25519Exchange { secret, public })
            }
            Group::Secp256r1 => {
                let secret = random_scalar(self.fill, |b| p256::SecretKey::from_slice(b).ok(), 32)?;
                let public = secret.public_key().to_sec1_point(false).as_bytes().into();
                Box::new(Secp256r1Exchange { secret, public })
            }
            Group::Secp384r1 => {
                let secret = random_scalar(self.fill, |b| p384::SecretKey::from_slice(b).ok(), 48)?;
                let public = secret.public_key().to_sec1_point(false).as_bytes().into();
                Box::new(Secp384r1Exchange { secret, public })
            }
        })
    }

    fn ffdhe_group(&self) -> Option<FfdheGroup<'static>> {
        // Not a finite-field group (and skipping rustls' default lookup keeps
        // the FFDHE parameters out of the binary).
        None
    }

    fn name(&self) -> NamedGroup {
        self.group.name()
    }
}

/// A uniformly random secret scalar: random bytes, retried in the rare case
/// they are zero or not below the group order.
fn random_scalar<K>(fill: fn(&mut [u8]), parse: impl Fn(&[u8]) -> Option<K>, len: usize) -> Result<K, Error> {
    let mut bytes = Zeroizing::new([0u8; 48]);
    let bytes = &mut bytes[..len];
    for _ in 0..SCALAR_ATTEMPTS {
        fill(bytes);
        if let Some(key) = parse(bytes) {
            return Ok(key);
        }
    }
    Err(GetRandomFailed.into())
}

fn invalid_key_share() -> Error {
    PeerMisbehaved::InvalidKeyShare.into()
}

struct X25519Exchange {
    secret: x25519_dalek::StaticSecret,
    public: [u8; 32],
}

impl ActiveKeyExchange for X25519Exchange {
    fn complete(self: Box<Self>, peer_pub_key: &[u8]) -> Result<SharedSecret, Error> {
        let peer: [u8; 32] = peer_pub_key.try_into().map_err(|_| invalid_key_share())?;
        let shared = self.secret.diffie_hellman(&x25519_dalek::PublicKey::from(peer));
        // An all-zero result means the peer sent a low-order point.
        if !shared.was_contributory() {
            return Err(invalid_key_share());
        }
        Ok(SharedSecret::from(&shared.as_bytes()[..]))
    }

    fn pub_key(&self) -> &[u8] {
        &self.public
    }

    fn ffdhe_group(&self) -> Option<FfdheGroup<'static>> {
        None
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::X25519
    }
}

/// Whether `point` has the shape of an uncompressed point (`04 || X || Y`)
/// for a curve with `field_len`-byte coordinates; TLS allows no other form.
fn is_uncompressed(point: &[u8], field_len: usize) -> bool {
    point.len() == 1 + 2 * field_len && point[0] == 0x04
}

struct Secp256r1Exchange {
    secret: p256::SecretKey,
    public: Box<[u8]>,
}

impl ActiveKeyExchange for Secp256r1Exchange {
    fn complete(self: Box<Self>, peer_pub_key: &[u8]) -> Result<SharedSecret, Error> {
        if !is_uncompressed(peer_pub_key, 32) {
            return Err(invalid_key_share());
        }
        // Decoding checks that the point is on the curve (and not infinity).
        let peer = p256::PublicKey::from_sec1_bytes(peer_pub_key).map_err(|_| invalid_key_share())?;
        let shared = self.secret.diffie_hellman(&peer);
        Ok(SharedSecret::from(&shared.raw_secret_bytes()[..]))
    }

    fn pub_key(&self) -> &[u8] {
        &self.public
    }

    fn ffdhe_group(&self) -> Option<FfdheGroup<'static>> {
        None
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::secp256r1
    }
}

struct Secp384r1Exchange {
    secret: p384::SecretKey,
    public: Box<[u8]>,
}

impl ActiveKeyExchange for Secp384r1Exchange {
    fn complete(self: Box<Self>, peer_pub_key: &[u8]) -> Result<SharedSecret, Error> {
        if !is_uncompressed(peer_pub_key, 48) {
            return Err(invalid_key_share());
        }
        let peer = p384::PublicKey::from_sec1_bytes(peer_pub_key).map_err(|_| invalid_key_share())?;
        let shared = self.secret.diffie_hellman(&peer);
        Ok(SharedSecret::from(&shared.raw_secret_bytes()[..]))
    }

    fn pub_key(&self) -> &[u8] {
        &self.public
    }

    fn ffdhe_group(&self) -> Option<FfdheGroup<'static>> {
        None
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::secp384r1
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/libraries/tls/provider/kx/tests.rs"]
mod tests;
