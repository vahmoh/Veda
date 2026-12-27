// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How the loader enters the kernel on AMD64: in 64-bit long mode, with
//! interrupts disabled, no-execute pages and supervisor write protection
//! enabled, through `extern "sysv64" fn(&'static BootInfo) -> !` (the
//! `BootInfo` in `rdi`), on page tables in which the direct map, at
//! [`HHDM_BASE`], covers all RAM and the low 4 GiB (where a PC's devices'
//! registers are), and the kernel is in the top 2 GiB, at [`KERNEL_BASE`].

/// Virtual base address of the higher-half direct map of physical memory.
pub const HHDM_BASE: u64 = 0xFFFF_8000_0000_0000;

/// Link address of the kernel image.
pub const KERNEL_BASE: u64 = 0xFFFF_FFFF_8000_0000;
