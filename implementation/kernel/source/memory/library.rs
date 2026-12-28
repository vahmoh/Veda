// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the kernel decides of memory that takes neither the hardware nor the
//! kernel's own state (the kernel's own part is `mod.rs`, beside this).
//!
//! * [`frames`]: what the allocator of physical memory frames is made of:
//!   the searches of its bitmap, and the pages it can take back.
//! * [`slabs`]: the heap's small allocations.

pub mod frames;
pub mod slabs;
