// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the kernel decides that takes neither the hardware nor the kernel's
//! own state, apart from the kernel itself (`main.rs`), so that it can be
//! tested on the host.
//!
//! * [`firmware`]: the sleep types that turn the machine off, as its DSDT
//!   has them.
//! * [`memory`]: the searches of the frame allocator's bitmap, the pages the
//!   kernel can take back when memory is short, and the slabs of its heap.
//! * [`virtualization`]: what is mapped in a guest's memory, and what was
//!   unmapped that its devices may still reach.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

#[path = "firmware/library.rs"]
pub mod firmware;
#[path = "memory/library.rs"]
pub mod memory;
#[path = "virtualization/library.rs"]
pub mod virtualization;
