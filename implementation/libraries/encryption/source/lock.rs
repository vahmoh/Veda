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
pub(crate) mod tests {
    use core::cell::Cell;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::vec::Vec;

    use super::*;
    use crate::Cipher;

    /// So little that a test can try many locks.
    const CHEAP: Costs = Costs { memory: 64, passes: 3 };
    const PASSWORD: &str = "correct horse battery";

    fn key() -> Key {
        Key::new(&core::array::from_fn(|i| i as u8))
    }

    fn random() -> [u8; RANDOM] {
        core::array::from_fn(|i| 100 + i as u8)
    }

    fn cheap() -> Lock {
        cheap_lock(&key(), PASSWORD)
    }

    /// A lock that costs little to open.
    pub(crate) fn cheap_lock(key: &Key, password: &str) -> Lock {
        Lock::seal(key, password, &random(), CHEAP).unwrap()
    }

    /// The heap of the tests: it refuses more than a test allows at a time,
    /// and notes what is given back to it with something still in it.
    struct Watched;

    std::thread_local! {
        static ALLOWED: Cell<usize> = const { Cell::new(usize::MAX) };
        static IS_WATCHED: Cell<bool> = const { Cell::new(false) };
        static GIVEN_BACK: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    // SAFETY: all of it is the system's heap; a refusal is a null pointer,
    // as it is there.
    unsafe impl GlobalAlloc for Watched {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if layout.size() > ALLOWED.get() {
                return core::ptr::null_mut();
            }
            // SAFETY: the caller's promises are the system heap's.
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
            if IS_WATCHED.get() {
                // SAFETY: the library fills all of what it allocates, and
                // tests watch nothing else.
                let bytes = unsafe { core::slice::from_raw_parts(at, layout.size()) };
                let (all, dirty) = GIVEN_BACK.get();
                GIVEN_BACK.set((all + 1, dirty + usize::from(bytes.iter().any(|&byte| byte != 0))));
            }
            // SAFETY: the caller's promises are the system heap's.
            unsafe { System.dealloc(at, layout) }
        }
    }

    #[global_allocator]
    static HEAP: Watched = Watched;

    /// How many allocations `work` gives back, and how many of them still
    /// hold something.
    fn given_back(work: impl FnOnce()) -> (usize, usize) {
        GIVEN_BACK.set((0, 0));
        IS_WATCHED.set(true);
        work();
        IS_WATCHED.set(false);
        GIVEN_BACK.get()
    }

    #[test]
    fn a_lock_opens_with_its_password_alone() {
        let lock = cheap();
        assert_eq!(lock.open(PASSWORD).unwrap().bytes(), key().bytes());
        for wrong in ["", "correct horse batter", "correct horse battery ", "Correct horse battery", "\0"] {
            assert_eq!(lock.open(wrong).err(), Some(Refused::WrongPassword), "{wrong:?}");
        }
        let again = Lock::from_bytes(lock.bytes());
        assert_eq!(again.open(PASSWORD).unwrap().bytes(), key().bytes());
    }

    /// Two locks of one key and one password have nothing in common to see.
    #[test]
    fn another_salt_makes_another_lock() {
        let mut other = random();
        other[RANDOM - 1] ^= 1;
        let other = Lock::seal(&key(), PASSWORD, &other, CHEAP).unwrap();
        assert!(cheap().0[SEALED..].iter().zip(&other.0[SEALED..]).filter(|(a, b)| a == b).count() < 8);
        assert_eq!(other.open(PASSWORD).unwrap().bytes(), key().bytes());
    }

    /// The lock that OpenSSL 3.5's Argon2id and ChaCha20-Poly1305 make of
    /// the same password, key and salt: what locks are on disks.
    #[test]
    fn locks_are_as_another_implementation_makes_them() {
        let mut expected = Vec::new();
        expected.extend([1, 0, 0, 0, 64, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0]);
        expected.extend(random());
        expected.extend([0; 96]);
        expected.extend((0..80 * 2).step_by(2).map(|i| u8::from_str_radix(&SEALED_BY_OPENSSL[i..i + 2], 16).unwrap()));
        assert_eq!(cheap().bytes()[..], expected);
    }

    const SEALED_BY_OPENSSL: &str = "0f240d260dbbbd6066aadf164713115ed0bb3fb10badf32f262358e77f4abb0d\
                                     c404219f882e2459e6fd6370681dfdc1871e64fa8d5036b1520c2b86bdab6256\
                                     363b0ff30133b2edfada1f4cd431da0b";

    /// Whatever byte of it is changed, it opens with no password: of the
    /// version, as a newer one, which this Veda does not try.
    #[test]
    fn a_damaged_lock_does_not_open() {
        let lock = cheap();
        for at in 0..LOCK {
            for change in [0x01, 0x80] {
                let mut damaged = lock;
                damaged.0[at] ^= change;
                // Else the next line would take terabytes, or years.
                let is_bounded =
                    |costs: Costs| costs.memory <= Costs::MOST.memory && costs.passes <= Costs::MOST.passes;
                assert!(damaged.costs().is_none_or(is_bounded), "byte {at}");
                let refused = if damaged.number(0) > VERSION { Refused::Newer } else { Refused::WrongPassword };
                assert_eq!(damaged.open(PASSWORD).err(), Some(refused), "byte {at}");
                assert_eq!(damaged.is_newer(), refused == Refused::Newer);
                assert_eq!(refused == Refused::Newer, at < 4 && (at, change) != (0, 0x01), "byte {at}");
            }
        }
        assert_eq!(Lock::from_bytes(&[0; LOCK]).open("").err(), Some(Refused::WrongPassword));
        assert_eq!(Lock::from_bytes(&[0xFF; LOCK]).open("").err(), Some(Refused::Newer));
    }

    /// No memory is asked for, and no time spent, before the bounds are
    /// looked at.
    #[test]
    fn a_lock_cannot_ask_for_more_than_it_may() {
        let asking = |memory: u32, passes: u32| {
            let mut lock = cheap();
            lock.0[MEMORY..][..4].copy_from_slice(&memory.to_le_bytes());
            lock.0[PASSES..][..4].copy_from_slice(&passes.to_le_bytes());
            lock
        };
        let Costs { memory, passes } = Costs::MOST;
        for (memory, passes) in
            [(u32::MAX, 1), (memory + 1, 1), (64, u32::MAX), (64, passes + 1), (0, 1), (7, 1), (64, 0)]
        {
            let lock = asking(memory, passes);
            assert_eq!(lock.costs(), None);
            // Refused before any memory is asked for.
            ALLOWED.set(0);
            let refused = lock.open(PASSWORD).err();
            ALLOWED.set(usize::MAX);
            assert_eq!(refused, Some(Refused::WrongPassword), "{memory} KiB, {passes} passes");
        }
        assert_eq!(asking(memory, passes).costs(), Some(Costs::MOST));
    }

    #[test]
    fn too_little_memory_is_not_a_wrong_password() {
        let lock = cheap();
        let (key, random) = (key(), random());
        ALLOWED.set(CHEAP.memory as usize * 1024 - 1);
        let (opened, made) = (lock.open(PASSWORD), Lock::seal(&key, PASSWORD, &random, CHEAP));
        ALLOWED.set(usize::MAX);
        assert_eq!(opened.err(), Some(Refused::NoMemory));
        assert_eq!(made.err(), Some(Refused::NoMemory));
    }

    #[test]
    fn what_is_given_back_to_the_heap_is_wiped() {
        let lock = cheap();
        let (key, random) = (key(), random());
        // What Argon2id worked in, and the key.
        assert_eq!(given_back(|| drop(lock.open(PASSWORD))), (2, 0));
        assert_eq!(given_back(|| drop(lock.open("wrong"))), (2, 0));
        assert_eq!(given_back(|| _ = Lock::seal(&key, PASSWORD, &random, CHEAP)), (1, 0));
        // What AES makes of the key.
        assert_eq!(given_back(|| drop(Cipher::new(&key))), (1, 0));
    }

    /// As the installer makes one: it costs what new locks cost.
    #[test]
    fn a_new_lock_costs_what_it_should() {
        let lock = Lock::new(&key(), PASSWORD, &random()).unwrap();
        assert_eq!(lock.costs(), Some(Costs::NEW));
        assert_eq!(lock.open(PASSWORD).unwrap().bytes(), key().bytes());
    }

    /// Whoever changes a password opens the lock, and makes a new one: what
    /// they look for is enough for both.
    #[test]
    fn a_lock_says_what_memory_it_takes() {
        let with = |memory: u32| {
            let mut lock = cheap();
            lock.0[MEMORY..][..4].copy_from_slice(&memory.to_le_bytes());
            lock.memory()
        };
        assert_eq!(with(CHEAP.memory), 256 << 20);
        assert_eq!(with(Costs::MOST.memory), 1 << 30);
        // One that no password opens asks for nothing.
        assert_eq!(with(u32::MAX), 256 << 20);
    }
}
