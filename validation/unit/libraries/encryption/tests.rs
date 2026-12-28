// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `encryption`.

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
