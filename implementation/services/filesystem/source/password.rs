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
#[path = "../../../../verification/unit/services/filesystem/password/tests.rs"]
mod tests;
