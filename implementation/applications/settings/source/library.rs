// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What Settings decides, apart from its window (the program, `main.rs`),
//! so that it can be tested on the host.
//!
//! * [`new_account`]: the form that adds an account, and what the accounts
//!   service is then asked for.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod new_account;
