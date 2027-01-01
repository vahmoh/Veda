// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the kernel decides of what the firmware describes that takes
//! neither the hardware nor the kernel's own state (the kernel's own part
//! is `mod.rs`, beside this).
//!
//! * [`sleep`]: the sleep types that turn the machine off.

pub mod sleep;
