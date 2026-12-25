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
mod tests {
    use super::*;

    /// A superblock with a lock of these bytes.
    fn superblock_with(lock: &Lock) -> [u8; BLOCK] {
        let mut block = [0; BLOCK];
        block[..8].copy_from_slice(&superblock::MAGIC);
        block[superblock::TO_READ] = superblock::ENCRYPTED as u8;
        block[superblock::LOCK..][..LOCK].copy_from_slice(lock.bytes());
        block
    }

    /// Either superblock is enough, and while they differ both passwords
    /// open the home.
    #[test]
    fn a_home_opens_with_the_lock_of_either_superblock() {
        let key = Key::new(&[7; KEY]);
        let (old, new) = (lock::tests::cheap_lock(&key, "old password"), lock::tests::cheap_lock(&key, "new password"));
        let (old_block, new_block) = (superblock_with(&old), superblock_with(&new));
        let nothing = [0; BLOCK];
        for (first, last) in [
            (Some(&new_block), None),
            (None, Some(&new_block)),
            (Some(&nothing), Some(&new_block)),
            (Some(&new_block), Some(&new_block)),
        ] {
            let locks = Locks::read(first.map(|block| &block[..]), last.map(|block| &block[..])).unwrap();
            assert_eq!(locks, Locks { first: new, other: None });
            assert_eq!(locks.open("new password").unwrap().bytes(), key.bytes());
            assert_eq!(locks.open("old password").err(), Some(Refused::WrongPassword));
        }
        let both = Locks::read(Some(&old_block), Some(&new_block)).unwrap();
        for password in ["old password", "new password"] {
            assert_eq!(both.open(password).unwrap().bytes(), key.bytes());
        }
        assert_eq!(both.open("another").err(), Some(Refused::WrongPassword));
        assert_eq!(Locks::read(None, None), None);
        assert_eq!(Locks::read(Some(&nothing), None), None);
    }

    /// A lock of a newer version beside one of this version leaves that to
    /// be opened, and a wrong password is one that can be typed again.
    #[test]
    fn a_lock_of_a_newer_version_does_not_hide_the_other() {
        let key = Key::new(&[7; KEY]);
        let known = lock::tests::cheap_lock(&key, "password");
        let mut newer = *known.bytes();
        newer[0] = 2;
        let newer = Lock::from_bytes(&newer);
        for (first, other) in [(known, newer), (newer, known)] {
            let locks = Locks { first, other: Some(other) };
            assert!(!locks.are_newer());
            assert_eq!(locks.open("password").unwrap().bytes(), key.bytes());
            assert_eq!(locks.open("another").err(), Some(Refused::WrongPassword));
        }
        let locks = Locks { first: newer, other: None };
        assert!(locks.are_newer());
        assert_eq!(locks.open("password").err(), Some(Refused::Newer));
    }

    #[test]
    fn a_key_that_is_taken_leaves_nothing() {
        let mut bytes = core::array::from_fn(|i| i as u8);
        assert_eq!(Key::take(&mut bytes).bytes(), &core::array::from_fn(|i| i as u8));
        assert_eq!(bytes, [0; KEY]);
    }

    #[test]
    fn the_lock_is_found_in_a_superblock_that_has_one() {
        let mut block = [0; BLOCK];
        block[..8].copy_from_slice(&superblock::MAGIC);
        block[superblock::TO_READ] = superblock::ENCRYPTED as u8;
        block[superblock::LOCK..][..LOCK].copy_from_slice(&core::array::from_fn::<u8, LOCK, _>(|i| i as u8));
        let lock = lock_in(&block).unwrap();
        assert_eq!(lock.bytes(), &core::array::from_fn(|i| i as u8));
        // Beside features that this version does not know.
        block[superblock::TO_READ + 1] = 0x80;
        assert_eq!(lock_in(&block), Some(lock));

        // None in what is cut short, in another home's, or where no home is.
        assert_eq!(lock_in(&block[..superblock::LOCK + LOCK]), Some(lock));
        assert_eq!(lock_in(&block[..superblock::LOCK + LOCK - 1]), None);
        assert_eq!(lock_in(&[]), None);
        block[superblock::TO_READ] = 0;
        assert_eq!(lock_in(&block), None);
        block[superblock::TO_READ] = superblock::ENCRYPTED as u8;
        block[7] = b'1';
        assert_eq!(lock_in(&block), None);
    }
}
