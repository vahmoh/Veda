// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the device manager decides that takes neither the devices nor its
//! own objects, apart from the program (`main.rs`), so that it can be
//! tested on the host.
//!
//! * [`gpio`]: the pads of Intel's GPIO controllers: which one an ACPI pin
//!   number is, who may use it, and how it interrupts; and a controller as
//!   its registers behave, for tests.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

#[path = "gpio/library.rs"]
pub mod gpio;
