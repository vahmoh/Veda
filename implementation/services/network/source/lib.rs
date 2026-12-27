// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the network service does apart from its clients and its devices (the
//! program, `main.rs`), so that it can be tested on the host.
//!
//! * [`stack`]: the network stack, on smoltcp: the interfaces and their
//!   addresses, routes, names, sockets, and the firewall.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod stack;
