// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `bluetooth` — Bluetooth for Veda, above the controller and its L2CAP:
//!
//! * [`uuid`], [`class`], [`eir`]: UUIDs, classes of device and what devices
//!   say of themselves as they are found;
//! * [`sdp`]: service discovery, the server of this computer's records and
//!   the client that asks a device for its own;
//! * [`avdtp`], [`a2dp`]: the signalling of audio streams, and an A2DP
//!   source's procedures, codec configuration and media packets;
//! * [`sbc`]: the SBC codec's encoder;
//! * [`store`], [`policy`]: paired devices and their file, and what to do
//!   when (which PIN to try, when to connect again);
//! * [`client`]: the Bluetooth service's API, for applications.
//!
//! Everything a device sends is untrusted: parsers are bounded and return
//! errors, never panic. The code is `no_std`, and runs inside Veda and in
//! host tests.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod a2dp;
pub mod avdtp;
pub mod class;
pub mod client;
pub mod eir;
pub mod policy;
pub mod sbc;
pub mod sdp;
pub mod store;
pub mod uuid;
