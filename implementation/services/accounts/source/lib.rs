// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the accounts service decides, apart from whom it talks to and what
//! it keeps (the program, `main.rs`), so that it can be tested on the host.
//!
//! * [`names`]: login names and full names: which an account may have, and
//!   the login name to suggest for a full name.
//! * [`password`]: a password's record, a salted Argon2id hash in the PHC
//!   string format, checked as it is read back; which new passwords are
//!   taken.
//! * [`throttle`]: how long an account waits after wrong passwords, and the
//!   record of every account's waits, which outlives a restart.
//! * [`database`]: the accounts, what is kept of them, and the rules every
//!   change keeps: user ids never given twice, names of their own, an
//!   administrator who can sign in.
//! * [`policy`]: which program may ask what, and what an account may
//!   change of which.
//!
//! The service (`main.rs`) keeps the database in its private directory,
//! hashes on a thread of its own, makes and removes homes, and begins and
//! ends sessions through `init`.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod database;
pub mod names;
pub mod password;
pub mod policy;
pub mod throttle;
