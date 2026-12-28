// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What `init` decides, apart from the program around it (`main.rs`), so
//! that it can be tested on the host.
//!
//! * [`connections`]: how many connections, and services' names, programs
//!   may have at `init`, and the connections that wait for their service.
//! * [`manifests`]: the applications' manifests, the system image's and the
//!   installed packages', and which of the packages' applications the
//!   launcher lists and starts.
//! * [`sessions`]: the account signed in at the computer's screen, which the
//!   applications run as, and who begins and ends its session.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod connections;
pub mod manifests;
pub mod sessions;
