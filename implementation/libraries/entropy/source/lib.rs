// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The kernel's random number generator.
//!
//! * [`Generator`]: a cryptographically secure generator in the style of
//!   Linux's: an entropy pool hashed with BLAKE2s (RFC 7693) feeds the key
//!   of a ChaCha20 stream (RFC 8439), and every request replaces the key
//!   with fresh keystream before returning ("fast key erasure"), so a later
//!   compromise of the state does not reveal earlier output.
//! * [`FastPool`]: a cheap pool for interrupt timing, folded into a
//!   [`Generator`].
//!
//! ChaCha20 and BLAKE2s are RustCrypto's (`chacha20`, `blake2`), which wipe
//! their state when it is dropped; on the soft-float targets of the loader
//! and kernel they run their portable code
//! (`.cargo/architectures/<architecture>/config.toml`). The crate has no
//! platform code: the kernel supplies the entropy (firmware seed, the
//! processor's random number generators, timing jitter, interrupt timing)
//! and the locking. It is `no_std` and does not allocate, so the kernel can
//! use it.

#![no_std]

#[cfg(test)]
extern crate std;

use blake2::{Blake2s256, Digest};
use chacha20::ChaCha20;
use chacha20::cipher::{KeyIvInit, StreamCipher};

/// Bytes in a generator key.
pub const KEY_LEN: usize = 32;

/// A ChaCha20-based generator with an entropy pool.
///
/// Feed entropy with [`Generator::mix`], fold the pool into the key with
/// [`Generator::reseed`], and draw output with [`Generator::fill`]. The
/// caller decides when to reseed (the kernel does it at boot and then
/// periodically).
#[derive(Clone)]
pub struct Generator {
    key: [u8; KEY_LEN],
    /// BLAKE2s over every input so far (`None` until the first: a hash's
    /// state cannot be made in a `const`, as the kernel's static needs).
    pool: Option<Blake2s256>,
    /// Number of entropy inputs mixed into the pool since the last reseed.
    pending_inputs: u32,
    reseeds: u64,
}

impl Generator {
    /// A generator whose key and pool start from fixed values: it must be
    /// seeded with [`Generator::mix`] and [`Generator::reseed`] before its
    /// output is unpredictable.
    pub const fn new() -> Generator {
        Generator { key: [0; KEY_LEN], pool: None, pending_inputs: 0, reseeds: 0 }
    }

    /// Mixes `data` into the entropy pool. Inputs never reduce the
    /// unpredictability of the pool, so untrusted data may be mixed too.
    pub fn mix(&mut self, data: &[u8]) {
        // Length-prefix each input so concatenations cannot collide.
        let pool = self.pool.get_or_insert_with(Blake2s256::new);
        pool.update((data.len() as u64).to_le_bytes());
        pool.update(data);
        self.pending_inputs = self.pending_inputs.saturating_add(1);
    }

    /// Folds the entropy pool into the key: `key = BLAKE2s(key ‖ pool)`.
    /// The pool keeps accumulating (it is chained, not cleared).
    pub fn reseed(&mut self) {
        let pool = self.pool.get_or_insert_with(Blake2s256::new);
        let pool_digest = pool.clone().finalize();
        let mut h = Blake2s256::new();
        h.update(b"veda reseed");
        h.update(self.key);
        h.update(pool_digest);
        h.update(self.reseeds.to_le_bytes());
        self.key = h.finalize().into();
        // Chain the pool so the next digest depends on everything so far.
        pool.update(pool_digest);
        self.reseeds += 1;
        self.pending_inputs = 0;
    }

    /// How many times the generator has been reseeded.
    pub fn reseed_count(&self) -> u64 {
        self.reseeds
    }

    /// Entropy inputs mixed since the last reseed.
    pub fn pending_inputs(&self) -> u32 {
        self.pending_inputs
    }

    /// Fills `out` with random bytes (at most 256 GiB, ChaCha20's stream
    /// under one key and nonce).
    ///
    /// The key's ChaCha20 stream (a zero nonce, from block 0): its first 32
    /// bytes become the next key and are never output; the rest of it is
    /// the output.
    pub fn fill(&mut self, out: &mut [u8]) {
        let mut stream = ChaCha20::new(&self.key.into(), &[0; 12].into());
        let mut next = [0u8; KEY_LEN];
        stream.apply_keystream(&mut next);
        out.fill(0);
        stream.apply_keystream(out);
        self.key = next;
    }

    /// Returns a random `u64`.
    pub fn next_u64(&mut self) -> u64 {
        let mut b = [0u8; 8];
        self.fill(&mut b);
        u64::from_le_bytes(b)
    }
}

impl Default for Generator {
    fn default() -> Self {
        Generator::new()
    }
}

/// A small mixing pool for interrupt timestamps: cheap enough to run on
/// every interrupt, folded into a [`Generator`] at reseed time. It is not a
/// cryptographic hash; it only has to retain the timing variations until
/// BLAKE2s condenses them.
#[derive(Debug, Clone, Copy, Default)]
pub struct FastPool {
    lanes: [u64; 4],
    count: u32,
}

impl FastPool {
    pub const fn new() -> FastPool {
        FastPool { lanes: [0; 4], count: 0 }
    }

    /// Mixes one sample (for example a clock counter reading and an interrupt
    /// vector).
    pub fn add(&mut self, a: u64, b: u64) {
        // A SipHash-like round over the four lanes.
        let l = &mut self.lanes;
        l[0] ^= a;
        l[1] ^= b;
        l[0] = l[0].wrapping_add(l[1]);
        l[1] = l[1].rotate_left(13) ^ l[0];
        l[0] = l[0].rotate_left(32);
        l[2] = l[2].wrapping_add(l[3]);
        l[3] = l[3].rotate_left(16) ^ l[2];
        l[0] = l[0].wrapping_add(l[3]);
        l[3] = l[3].rotate_left(21) ^ l[0];
        l[2] = l[2].wrapping_add(l[1]);
        l[1] = l[1].rotate_left(17) ^ l[2];
        l[2] = l[2].rotate_left(32);
        self.count = self.count.wrapping_add(1);
    }

    /// Samples mixed since the pool was last drained.
    pub fn count(&self) -> u32 {
        self.count
    }

    /// Returns the pool contents and resets it.
    pub fn drain(&mut self) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (i, lane) in self.lanes.iter().enumerate() {
            out[i * 8..i * 8 + 8].copy_from_slice(&lane.to_le_bytes());
        }
        *self = FastPool::new();
        out
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/entropy/tests.rs"]
mod tests;
