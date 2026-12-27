// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! SHA-2 hashes and HMAC for rustls.
//!
//! The TLS 1.3 key schedule (HKDF) and the TLS 1.2 PRF are rustls' generic
//! implementations over the HMAC defined here (`HkdfUsingHmac`,
//! `PrfUsingHmac`).

use alloc::boxed::Box;
use core::marker::PhantomData;

use hmac::{EagerHash, KeyInit, Mac};
use rustls::crypto::hash::{self, HashAlgorithm};
use rustls::crypto::hmac as tls_hmac;
use sha2::{Digest, Sha256, Sha384};

/// A hash function of the `sha2` crate.
pub(crate) struct Sha2<D> {
    algorithm: HashAlgorithm,
    _digest: PhantomData<fn() -> D>,
}

impl<D> Sha2<D> {
    const fn new(algorithm: HashAlgorithm) -> Self {
        Sha2 { algorithm, _digest: PhantomData }
    }
}

pub(crate) static SHA256: Sha2<Sha256> = Sha2::new(HashAlgorithm::SHA256);
pub(crate) static SHA384: Sha2<Sha384> = Sha2::new(HashAlgorithm::SHA384);

impl<D: Digest + Clone + Send + Sync + 'static> hash::Hash for Sha2<D> {
    fn start(&self) -> Box<dyn hash::Context> {
        Box::new(Context(D::new()))
    }

    fn hash(&self, data: &[u8]) -> hash::Output {
        hash::Output::new(&D::digest(data))
    }

    fn output_len(&self) -> usize {
        <D as Digest>::output_size()
    }

    fn algorithm(&self) -> HashAlgorithm {
        self.algorithm
    }
}

/// An incremental hash computation.
struct Context<D>(D);

impl<D: Digest + Clone + Send + Sync + 'static> hash::Context for Context<D> {
    fn fork_finish(&self) -> hash::Output {
        hash::Output::new(&self.0.clone().finalize())
    }

    fn fork(&self) -> Box<dyn hash::Context> {
        Box::new(Context(self.0.clone()))
    }

    fn finish(self: Box<Self>) -> hash::Output {
        hash::Output::new(&self.0.finalize())
    }

    fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }
}

/// HMAC with a hash function of the `sha2` crate.
pub(crate) struct Hmac<D>(PhantomData<fn() -> D>);

pub(crate) static HMAC_SHA256: Hmac<Sha256> = Hmac(PhantomData);
pub(crate) static HMAC_SHA384: Hmac<Sha384> = Hmac(PhantomData);

impl<D: EagerHash + Send + Sync + 'static> tls_hmac::Hmac for Hmac<D>
where
    hmac::Hmac<D>: Send + Sync,
{
    fn with_key(&self, key: &[u8]) -> Box<dyn tls_hmac::Key> {
        // HMAC takes keys of any length (longer ones are hashed first).
        let mac = <hmac::Hmac<D> as KeyInit>::new_from_slice(key).expect("HMAC accepts any key length");
        Box::new(HmacKey(mac))
    }

    fn hash_output_len(&self) -> usize {
        <D as Digest>::output_size()
    }
}

/// An HMAC instance that has absorbed its key; each tag starts from a copy.
struct HmacKey<D: EagerHash>(hmac::Hmac<D>);

impl<D: EagerHash + Send + Sync + 'static> tls_hmac::Key for HmacKey<D>
where
    hmac::Hmac<D>: Send + Sync,
{
    fn sign_concat(&self, first: &[u8], middle: &[&[u8]], last: &[u8]) -> tls_hmac::Tag {
        let mut mac = self.0.clone();
        mac.update(first);
        for part in middle {
            mac.update(part);
        }
        mac.update(last);
        tls_hmac::Tag::new(&mac.finalize().into_bytes())
    }

    fn tag_len(&self) -> usize {
        <D as Digest>::output_size()
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/libraries/tls/provider/hash/tests.rs"]
mod tests;
