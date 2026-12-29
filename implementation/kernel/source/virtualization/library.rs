// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the kernel decides of virtual machines that takes neither the
//! hardware nor the kernel's own state (the kernel's own part is `mod.rs`,
//! beside this).
//!
//! * [`mappings`]: what is mapped in a guest's memory, and what was unmapped
//!   that its devices may still reach.

pub mod mappings;
