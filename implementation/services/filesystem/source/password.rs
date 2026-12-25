// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A new password for a home that is encrypted (`vfs::change_password`).
//!
//! The home's key stays as it is, and nothing is encrypted again: the key is
//! locked with the new password. How the new lock gets to the disk is the
//! volume's business ([`Volume::set_lock`](crate::volume::Volume::set_lock)).

use encryption::{Lock, RANDOM, Refused, password};
use proto::fs::PasswordError;

/// The key that is in `lock`, which `current` opens, in a lock that `new`
/// opens, made with bytes that are random. It takes a second or two, and as
/// much memory as the lock [says](Lock::memory).
pub fn change(lock: &Lock, current: &str, new: &str, random: &[u8; RANDOM]) -> Result<Lock, PasswordError> {
    password::check(new).map_err(|_| PasswordError::Unfit)?;
    let key = lock.open(current).map_err(refused)?;
    let changed = Lock::new(&key, new, random).map_err(refused)?;
    // Soon nothing else will lead to the files. So it is tried before it is
    // relied on: with a lock that the computer made wrongly, all of them
    // would be lost.
    match changed.open(new) {
        Ok(opened) if opened.bytes() == key.bytes() => Ok(changed),
        Err(Refused::NoMemory) => Err(PasswordError::NoMemory),
        _ => Err(PasswordError::Failed),
    }
}

fn refused(why: Refused) -> PasswordError {
    match why {
        Refused::WrongPassword => PasswordError::WrongPassword,
        Refused::NoMemory => PasswordError::NoMemory,
        Refused::Newer => PasswordError::Failed,
    }
}

#[cfg(test)]
mod tests {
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
}
