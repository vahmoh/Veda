// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A home's key, encrypted with a password.
//!
//! Argon2id makes a key of the password, slowly and with much memory on
//! purpose: whoever has the disk can only try passwords, and each try costs
//! them as much. ChaCha20-Poly1305 encrypts the home's key with it and seals
//! the whole lock, so that one that was changed opens with no password. The
//! salt is new in every lock, so what Argon2id makes encrypts one key and
//! nothing else: the nonce is zeros.
//!
//! | Byte | What |
//! |------|------|
//! | 0 | The version: 1 |
//! | 4 | The memory that Argon2id works in, in KiB |
//! | 8 | Its passes over that memory |
//! | 16 | The salt, 64 bytes |
//! | 176 | The home's key, encrypted, 64 bytes |
//! | 240 | The seal, 16 bytes |
//!
//! The numbers have 4 bytes, the lowest first. The rest is zeros.

use alloc::vec::Vec;

use argon2::{Algorithm, Argon2, Block, Params, Version};
use chacha20poly1305::{AeadInOut, ChaCha20Poly1305, KeyInit, Nonce};
use zeroize::{Zeroize, Zeroizing, zeroize_stack};

use crate::{KEY, Key, LOCK, RANDOM, Refused, STACK};

const VERSION: u32 = 1;

const MEMORY: usize = 4;
const PASSES: usize = 8;
const SALT: usize = 16;
const SEALED: usize = 176;
const SEAL: usize = SEALED + KEY;

/// A home's key, encrypted with a password, as the home keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lock([u8; LOCK]);

impl Lock {
    /// A lock that `password` opens to give `key`, made with bytes that are
    /// random.
    pub fn new(key: &Key, password: &str, random: &[u8; RANDOM]) -> Result<Lock, Refused> {
        let lock = Lock::seal(key, password, random, Costs::NEW);
        zeroize_stack::<STACK>();
        lock
    }

    /// The lock of these bytes, whatever they are.
    pub fn from_bytes(bytes: &[u8; LOCK]) -> Lock {
        Lock(*bytes)
    }

    pub fn bytes(&self) -> &[u8; LOCK] {
        &self.0
    }

    /// Whether only a newer version of Veda knows this lock: no password
    /// opens it here.
    pub fn is_newer(&self) -> bool {
        self.number(0) > VERSION
    }

    /// The key, if this is the password.
    pub fn open(&self, password: &str) -> Result<Key, Refused> {
        let key = self.unseal(password);
        zeroize_stack::<STACK>();
        key
    }

    /// The bytes of memory that it takes to open this lock, or to make a
    /// new one if that takes more: what has to be free for its password to
    /// be changed.
    pub fn memory(&self) -> u64 {
        let most = self.costs().map_or(0, |costs| costs.memory).max(Costs::NEW.memory);
        u64::from(most) * 1024
    }

    /// Never a part of its caller, whose stack is not wiped.
    #[inline(never)]
    fn seal(key: &Key, password: &str, random: &[u8; RANDOM], costs: Costs) -> Result<Lock, Refused> {
        let mut bytes = [0; LOCK];
        bytes[..4].copy_from_slice(&VERSION.to_le_bytes());
        bytes[MEMORY..][..4].copy_from_slice(&costs.memory.to_le_bytes());
        bytes[PASSES..][..4].copy_from_slice(&costs.passes.to_le_bytes());
        bytes[SALT..][..RANDOM].copy_from_slice(random);
        let made = stretch(password, random, costs)?;
        let (head, rest) = bytes.split_at_mut(SEALED);
        let (sealed, seal) = rest.split_at_mut(KEY);
        sealed.copy_from_slice(key.bytes());
        let tag = ChaCha20Poly1305::new((&*made).into())
            .encrypt_inout_detached(&Nonce::default(), head, sealed.into())
            .expect("a key is not too long to encrypt");
        seal.copy_from_slice(&tag);
        Ok(Lock(bytes))
    }

    /// Never a part of its caller, whose stack is not wiped.
    #[inline(never)]
    fn unseal(&self, password: &str) -> Result<Key, Refused> {
        if self.is_newer() {
            return Err(Refused::Newer);
        }
        let costs = self.costs().ok_or(Refused::WrongPassword)?;
        let made = stretch(password, &self.0[SALT..][..RANDOM], costs)?;
        // Decrypted where it stays, and only if the seal is whole.
        let mut key = Key::new(&core::array::from_fn(|i| self.0[SEALED + i]));
        let seal: [u8; LOCK - SEAL] = core::array::from_fn(|i| self.0[SEAL + i]);
        ChaCha20Poly1305::new((&*made).into())
            .decrypt_inout_detached(&Nonce::default(), &self.0[..SEALED], key.0.as_mut_slice().into(), (&seal).into())
            .map_err(|_| Refused::WrongPassword)?;
        Ok(key)
    }

    /// What the lock says that a try costs; `None` if this version makes no
    /// such lock.
    fn costs(&self) -> Option<Costs> {
        let costs = Costs { memory: self.number(MEMORY), passes: self.number(PASSES) };
        let is_sound = self.number(0) == VERSION
            && (Params::MIN_M_COST..=Costs::MOST.memory).contains(&costs.memory)
            && (Params::MIN_T_COST..=Costs::MOST.passes).contains(&costs.passes);
        is_sound.then_some(costs)
    }

    fn number(&self, at: usize) -> u32 {
        u32::from_le_bytes(core::array::from_fn(|i| self.0[at + i]))
    }
}

/// What a try of a password costs: the memory that Argon2id works in (KiB),
/// and its passes over it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Costs {
    memory: u32,
    passes: u32,
}

impl Costs {
    /// Of a new lock: many times what an account's password costs, as this
    /// one is tried on whatever computer the disk is taken to.
    const NEW: Costs = Costs { memory: 256 * 1024, passes: 2 };
    /// The most that a lock can ask for. A disk may hold anything, and must
    /// not make the loader take all of the memory, or work without end.
    const MOST: Costs = Costs { memory: 1024 * 1024, passes: 8 };
}

/// Makes a key of a password: what the home's key is encrypted with.
fn stretch(password: &str, salt: &[u8], costs: Costs) -> Result<Zeroizing<[u8; 32]>, Refused> {
    let params = Params::new(costs.memory, costs.passes, 1, None).map_err(|_| Refused::WrongPassword)?;
    let blocks = params.block_count();
    let mut memory = Vec::new();
    memory.try_reserve_exact(blocks).map_err(|_| Refused::NoMemory)?;
    memory.resize(blocks, Block::new());
    let mut made = Zeroizing::new([0; 32]);
    let hashed = Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into_with_memory(
        password.as_bytes(),
        salt,
        &mut *made,
        &mut memory,
    );
    // It leads to what was made, and Argon2 leaves it as it is.
    memory.iter_mut().zeroize();
    hashed.map_err(|_| Refused::WrongPassword)?;
    Ok(made)
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/encryption/lock/tests.rs"]
pub(crate) mod tests;
