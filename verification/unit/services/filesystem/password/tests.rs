// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::password`.

use encryption::{KEY, Key, LOCK};

use super::*;

const CURRENT: &str = "correct horse battery";
const NEW: &str = "staple 42!";

fn random(first: u8) -> [u8; RANDOM] {
    core::array::from_fn(|i| first + i as u8)
}

/// The new password opens the new lock, to the same key, and the one
/// before does not.
#[test]
fn the_key_is_locked_with_the_new_password_alone() {
    let key = Key::new(&core::array::from_fn::<u8, KEY, _>(|i| i as u8));
    let lock = Lock::new(&key, CURRENT, &random(1)).unwrap();
    assert_eq!(change(&lock, "correct horse", NEW, &random(2)), Err(PasswordError::WrongPassword));
    let changed = change(&lock, CURRENT, NEW, &random(2)).unwrap();
    assert_eq!(changed.open(NEW).unwrap().bytes(), key.bytes());
    assert_eq!(changed.open(CURRENT).err(), Some(Refused::WrongPassword));
}

/// Nothing is worked out for a password that could not be typed as the
/// computer starts, nor for a lock that this version does not know.
#[test]
fn what_cannot_be_is_refused_at_once() {
    let mut newer = [0; LOCK];
    newer[0] = 2;
    let newer = Lock::from_bytes(&newer);
    for unfit in ["", "1234567", "passwörter", &"a".repeat(129)] {
        assert_eq!(change(&newer, CURRENT, unfit, &random(1)), Err(PasswordError::Unfit), "{unfit:?}");
    }
    assert_eq!(change(&newer, CURRENT, NEW, &random(1)), Err(PasswordError::Failed));
}
