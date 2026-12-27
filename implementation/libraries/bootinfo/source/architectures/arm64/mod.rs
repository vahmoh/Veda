// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How the loader enters the kernel on ARM64: at the *physical* address of
//! its entry point, with every exception masked and the MMU and the caches
//! off, at the exception level firmware left the processor in (EL2 or EL1).
//! The kernel sets its processors up itself, this one as the others. Given
//! are:
//!
//! * in `x0`, the [`BootInfo`](crate::BootInfo),
//! * in `x1`, the top of the stack, in the direct map,
//! * in `x2` and `x3`, the physical addresses of the loader's tables: for
//!   the low half of addresses (`TTBR0`), and for the high half (`TTBR1`).
//!
//! What the loader wrote may still be in the caches alone, but for the
//! kernel's image: memory holds that, so that its code runs without them.
//!
//! Addresses split the way the kernel's and programs' address spaces do:
//! the low half maps memory where it is, for the kernel's first code to run
//! there, and the high half is the kernel's: the direct map, at
//! [`HHDM_BASE`], covers the memory the firmware's map calls RAM and nothing
//! else, as a processor may fetch from anything mapped as memory, and the
//! kernel is in the top 2 GiB, at [`KERNEL_BASE`]. Both are as on AMD64.

/// Virtual base address of the higher-half direct map of physical memory.
pub const HHDM_BASE: u64 = 0xFFFF_8000_0000_0000;

/// Link address of the kernel image.
pub const KERNEL_BASE: u64 = 0xFFFF_FFFF_8000_0000;

/// The memory type of all that the loader's tables map, as their entries
/// name it: the index in `MAIR_EL1` that the kernel makes write-back memory.
pub const WRITE_BACK: u64 = 0;
