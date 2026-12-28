// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the driver VM's monitor decides that reaches no object of Veda's,
//! apart from the program (`main.rs`), so that its unit tests run on the
//! host. The program keeps the objects and makes the system calls; these
//! keep the books and say what may be done:
//!
//! * [`waits`]: the guest's waits that go on, within what the kernel waits
//!   on at once, and what becomes of each at the end of a round.
//! * [`window`]: where in the bridge's window of guest-physical memory the
//!   VMOs the guest maps go.
//! * [`ledger`]: what the guest makes Veda keep for it (memory, mappings),
//!   within its budget.
//! * [`functions`]: where the guest's PCI functions go on its bus, where
//!   their BARs go, how many MSIs each may have.
//! * [`ram`]: where the guest's RAM is in its address space, below 4 GiB
//!   and above.
//! * [`role`]: which of Veda's virtual machines it runs (the driver VM or
//!   the GPU VM), and what of Veda each one's Linux reaches.
//! * [`architecture`]: what is particular to the architecture; on AMD64 the
//!   PC's keyboard controller, as the guest may drive it.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

#[cfg(target_arch = "x86_64")]
#[path = "architectures/amd64/library.rs"]
pub mod architecture;
#[cfg(target_arch = "aarch64")]
#[path = "architectures/arm64/library.rs"]
pub mod architecture;
pub mod functions;
pub mod ledger;
pub mod ram;
pub mod role;
pub mod waits;
pub mod window;
