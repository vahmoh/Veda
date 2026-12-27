// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How long the screen waits without input before it locks: which times
//! are taken, what it is until the user chooses one, and the record of the
//! choice.
//!
//! * **The times** are `proto::lock`'s `IDLE_CHOICES_S`: never, or 1, 5,
//!   15 or 30 minutes. Nothing else is taken, from Settings or from disk.
//! * **Until the user chooses**, it follows the password: `DEFAULT_IDLE_S`
//!   (5 minutes) while one is set, never while none is. A password says
//!   the computer is to be kept from others, which an unattended unlocked
//!   screen defeats (the major desktops lock an idle one by default);
//!   without one, the lock screen keeps nothing from anyone (Enter unlocks
//!   it), and locking it unasked would only interrupt. A time chosen holds
//!   whatever becomes of the password.
//! * **The record** is the time chosen, in seconds. One that is not a time
//!   taken (damaged) counts as none chosen, so that the screen locks as it
//!   does by default rather than never.

use alloc::format;
use alloc::string::String;

use proto::lock::{DEFAULT_IDLE_S, IDLE_CHOICES_S, LockError};

/// Whether the screen may wait `seconds` without input before it locks.
pub fn acceptable(seconds: u32) -> Result<(), LockError> {
    if IDLE_CHOICES_S.contains(&seconds) { Ok(()) } else { Err(LockError::Invalid) }
}

/// How long the screen waits without input before it locks (seconds; 0:
/// never): the time `chosen` or, until one is, the default for whether a
/// `password` is set.
pub fn timeout(chosen: Option<u32>, password: bool) -> u32 {
    chosen.unwrap_or(if password { DEFAULT_IDLE_S } else { 0 })
}

/// The record of `seconds` chosen.
pub fn record(seconds: u32) -> String {
    format!("{seconds}\n")
}

/// The time a record read back says was chosen: `None` for one that is
/// not a time taken.
pub fn parse(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|s| acceptable(*s).is_ok())
}

#[cfg(test)]
#[path = "../../../../../verification/unit/shell/components/lock/idle/tests.rs"]
mod tests;
