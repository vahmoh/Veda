// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the Wi-Fi service does that takes neither a radio nor its clients,
//! apart from the program (`main.rs`), so that it can be tested on the host:
//! the protocol side of Wi-Fi (IEEE 802.11), and which network to join.
//!
//! * [`frame`], [`ie`]: MAC frames and information elements;
//! * [`rsn`]: RSN elements, cipher/AKM suites and the choice of security;
//! * [`crypto`], [`ccmp`]: key derivation, EAPOL-Key MICs, AES key wrap,
//!   CCMP-128 and BIP-CMAC-128;
//! * [`eapol`], [`handshake`]: EAPOL-Key frames and the 4-way and group key
//!   handshakes (the station's side; the access point's for the tests);
//! * [`sae`]: Simultaneous Authentication of Equals (WPA3-Personal);
//! * [`scan`], [`station`]: scan results and the station state machine (and
//!   for the tests an access point's, `ap`, to run it against);
//! * [`profile`], [`policy`]: saved networks, and the choice of network,
//!   retry delays and roaming.
//!
//! Everything here parses untrusted frames: parsers return errors instead
//! of panicking, and the cryptographic checks of the standard are applied
//! before any received key material is used. The tests use the published
//! IEEE 802.11 test vectors.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

#[cfg(test)]
#[path = "../../../../verification/unit/services/wlan/ap.rs"]
pub(crate) mod ap;
pub mod ccmp;
pub mod crypto;
pub mod eapol;
pub mod frame;
pub mod handshake;
pub mod ie;
pub mod policy;
pub mod profile;
pub mod rsn;
pub mod sae;
#[path = "scan/lib.rs"]
pub mod scan;
pub mod station;
#[cfg(test)]
#[path = "../../../../verification/unit/services/wlan/tests.rs"]
mod tests;
