// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Encryption of a home on its disk (documentation/FILESYSTEM.md).
//!
//! A home that is encrypted has a [`Key`] of its own, made at random, which
//! its blocks are encrypted with ([`Cipher`]). The home keeps the key too,
//! encrypted with a password: its [`Lock`], in both of its superblocks,
//! which are not encrypted themselves. Veda's loader asks for the password
//! as the computer starts, opens the lock and hands on the key.
//!
//! What is secret is wiped from memory once it is not needed any more: the
//! key, what is made of a password, and the memory and the stack that it is
//! made in.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod cipher;
mod lock;
pub mod password;

use alloc::boxed::Box;

use zeroize::Zeroize;

pub use cipher::Cipher;
pub use lock::Lock;

/// The bytes of a home's key.
pub const KEY: usize = 64;
/// The bytes of a lock.
pub const LOCK: usize = 256;
/// The random bytes a new lock is made with.
pub const RANDOM: usize = 64;
/// The bytes of the blocks that are encrypted.
pub const BLOCK: usize = 4096;

/// The stack that is wiped once something was worked out with a password or
/// a key: more than any of it takes (some 11 KiB).
const STACK: usize = 32 * 1024;

/// What is where in a home's superblock, for whoever has to find the lock
/// without knowing homes.
pub mod superblock {
    /// What it begins with.
    pub const MAGIC: [u8; 8] = *b"VHOMEFS2";
    /// Where the features are (2 bytes) that a version of Veda has to know
    /// to read the home, and the one that says that it is encrypted.
    pub const TO_READ: usize = 12;
    pub const ENCRYPTED: u16 = 1;
    /// Where the lock of a home that is encrypted is.
    pub const LOCK: usize = 128;
}

/// A home's key. It is wiped from memory once it is not needed any more.
pub struct Key(Box<[u8; KEY]>);

impl Key {
    /// A key of these bytes, which are random, or those of a key.
    pub fn new(bytes: &[u8; KEY]) -> Key {
        // Straight to where it stays: on the way there it would leave a
        // copy on the stack.
        let mut key = Key(Box::new([0; KEY]));
        key.0.copy_from_slice(bytes);
        key
    }

    /// The key of these bytes, which are wiped.
    pub fn take(bytes: &mut [u8; KEY]) -> Key {
        let key = Key::new(bytes);
        bytes.zeroize();
        key
    }

    pub fn bytes(&self) -> &[u8; KEY] {
        &self.0
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Why a lock was not opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The password is another, or the lock is damaged.
    WrongPassword,
    /// The lock is one that only a newer version of Veda knows.
    Newer,
    /// There is too little memory to work the password out.
    NoMemory,
}

/// The lock in the superblock at the start of these bytes; `None` if that
/// is no home's that is encrypted.
pub fn lock_in(superblock: &[u8]) -> Option<Lock> {
    let features = superblock.get(superblock::TO_READ..superblock::TO_READ + 2)?;
    let is_encrypted = u16::from_le_bytes(features.try_into().ok()?) & superblock::ENCRYPTED != 0;
    let lock = superblock.get(superblock::LOCK..superblock::LOCK + LOCK)?.try_into().ok()?;
    (superblock.starts_with(&superblock::MAGIC) && is_encrypted).then(|| Lock::from_bytes(lock))
}

/// The locks of a home that is encrypted, one in each of its superblocks.
/// They are the same, but for the moment in which its password is changed:
/// both passwords open it then.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locks {
    first: Lock,
    other: Option<Lock>,
}

impl Locks {
    /// Those in the first and in the last block of a home, as far as they
    /// could be read; `None` if there is none.
    pub fn read(first: Option<&[u8]>, last: Option<&[u8]>) -> Option<Locks> {
        let (first, last) = (first.and_then(lock_in), last.and_then(lock_in));
        Some(Locks { first: first.or(last)?, other: last.filter(|last| first.is_some_and(|first| first != *last)) })
    }

    fn all(&self) -> impl Iterator<Item = &Lock> {
        [Some(&self.first), self.other.as_ref()].into_iter().flatten()
    }

    /// Whether only a newer version of Veda knows them: no password opens
    /// them here.
    pub fn are_newer(&self) -> bool {
        self.all().all(Lock::is_newer)
    }

    /// The key, if this is the password of one of them.
    pub fn open(&self, password: &str) -> Result<Key, Refused> {
        let mut refused = Refused::Newer;
        for lock in self.all() {
            match lock.open(password) {
                Ok(key) => return Ok(key),
                // Whoever has two reasons hears the one that they can do
                // something about.
                Err(why) if refused != Refused::WrongPassword => refused = why,
                Err(_) => {}
            }
        }
        Err(refused)
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/encryption/tests.rs"]
mod tests;
