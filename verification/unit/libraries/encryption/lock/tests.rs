// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `encryption::lock`.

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
            let is_bounded = |costs: Costs| costs.memory <= Costs::MOST.memory && costs.passes <= Costs::MOST.passes;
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
    for (memory, passes) in [(u32::MAX, 1), (memory + 1, 1), (64, u32::MAX), (64, passes + 1), (0, 1), (7, 1), (64, 0)]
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
