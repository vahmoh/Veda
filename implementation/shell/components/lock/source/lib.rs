// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the lock screen decides, apart from how it draws and whom it talks
//! to (the program, `main.rs`), so that it can be tested on the host.
//!
//! * [`signin`]: who the lock screen is for, as the accounts service says:
//!   the account signed in, whose session it unlocks, or the accounts it
//!   signs in, of which the user chooses one when there are several.
//! * [`idle`]: how long the screen waits without input before it locks,
//!   what it is until the user chooses, and the record of the choice.
//! * [`screen`]: the lock screen's states (resting, choosing, asking,
//!   checking, unlocking), what moves it from one to the next, and its
//!   animations as functions of time.
//! * [`layout`]: where everything goes on a screen of any size.
//!
//! The lock service (`main.rs`) keeps the record of the time in its private
//! directory, has the accounts service check the passwords typed, and draws
//! what these say. Passwords are the accounts service's (`accounts`), which
//! keeps their records and counts the wrong ones.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod idle;
pub mod layout;
pub mod screen;
pub mod signin;
