// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the kernel decides that takes neither the hardware nor the kernel's
//! own state, apart from the kernel itself (`main.rs`), so that it can be
//! tested on the host.
//!
//! * [`memory`]: the searches of the frame allocator's bitmap, the pages the
//!   kernel can take back when memory is short, and the slabs of its heap.

#![no_std]

#[cfg(test)]
extern crate std;

#[path = "memory/library.rs"]
pub mod memory;
