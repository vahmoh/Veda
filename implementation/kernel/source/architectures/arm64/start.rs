// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! How a processor gets from where firmware leaves it to where the kernel
//! runs: the boot processor, on which the loader enters the kernel (see
//! `bootinfo::architecture`), and the others, which PSCI starts (`smp`).
//!
//! Each starts in this code at its physical address, at EL2 or EL1, with
//! its MMU and its caches off. It leaves it with them on, in one of two ways
//! that the rest of the kernel does not tell apart: at EL2 with the
//! Virtualization Host Extensions, where the `*_EL1` system registers name
//! EL2's and the kernel can run virtual machines, or at EL1, where firmware
//! or a hypervisor has EL2, or the processor has no VHE.

use core::arch::global_asm;

/// The memory types, as indices of [`MAIR`] that translation table entries
/// name.
pub mod memory_attribute {
    /// Normal memory, write-back: what the loader's tables map.
    pub const WRITE_BACK: u64 = bootinfo::architecture::WRITE_BACK;
    /// Normal memory, not cached: the writes of a burst may gather, as
    /// write-combining memory's do on other processors.
    pub const NON_CACHEABLE: u64 = 1;
    /// Device memory: devices' registers, whose accesses stay in order
    /// and whole. A write may be acknowledged on its way (Device-nGnRE).
    pub const DEVICE: u64 = 2;
}

/// `MAIR_EL1`: what each index of [`memory_attribute`] means: Normal
/// write-back (inner and outer, allocating), Normal non-cacheable,
/// Device-nGnRE.
const MAIR: u64 = 0xFF | 0x44 << 8 | 0x04 << 16;

/// `TCR_EL1`, but for the sizes that depend on the processor, which
/// `vk_start` fills in: 48-bit virtual addresses in both halves
/// (`T0SZ`, `T1SZ`), 4 KiB granules (`TG0`, `TG1`), and page tables in
/// write-back memory, shared with the other processors (`IRGN`, `ORGN`,
/// `SH`), so that walks see what the caches hold.
const TCR: u64 = 16 | 1 << 8 | 1 << 10 | 3 << 12 | 16 << 16 | 1 << 24 | 1 << 26 | 3 << 28 | 2 << 30;

/// `SCTLR_EL1`: the MMU and the caches on (`M`, `C`, `I`), the stack
/// pointer's alignment checked (`SA`, `SA0`). Programs may wait for events
/// (`nTWE`, `nTWI`), zero and clean cache lines, read the cache's geometry
/// and make their own code run (`DZE`, `UCT`, `UCI`), as a compiler's run
/// time does. The rest is what the architecture wants written as 1
/// (`EOS`, `TSCXT`, `EIS`, `SPAN`, `nTLSMD`, `LSMAOE`); the kernel clears
/// `SPAN` where there is PAN (`cpu`).
const SCTLR: u64 = 1
    | 1 << 2
    | 1 << 3
    | 1 << 4
    | 1 << 11
    | 1 << 12
    | 1 << 14
    | 1 << 15
    | 1 << 16
    | 1 << 18
    | 1 << 20
    | 1 << 22
    | 1 << 23
    | 1 << 26
    | 1 << 28
    | 1 << 29;

/// `HCR_EL2` while the kernel runs at EL2: the Virtualization Host
/// Extensions (`E2H`), with this processor's exceptions and its programs
/// its own (`TGE`), and those programs 64-bit (`RW`). `HCR_EL2` to run EL1
/// on is `RW` alone.
pub const HCR_HOST: u64 = 1 << 34 | 1 << 31 | 1 << 27;
/// `HCR_EL2`'s `RW`: EL1 is 64-bit.
const HCR_RW: u64 = 1 << 31;

/// `ICC_SRE_EL2`: the GIC's system registers, for EL2 (`SRE`) and EL1
/// (`Enable`).
const ICC_SRE: u64 = 1 << 3 | 1;

/// `CNTHCTL_EL2` to run EL1 on: its access to the physical counter and
/// timer does not trap.
const CNTHCTL_EL1: u64 = 3;

/// `CPTR_EL2` to run EL1 on (without `E2H`): only what the architecture
/// wants written as 1, so that its floating point does not trap.
const CPTR_EL1: u64 = 0x33FF;

/// `SPSR_EL2` to enter EL1 with: its own stack pointer, every exception
/// masked.
const SPSR_EL1H: u64 = 0xF << 6 | 5;

/// `SCTLR_EL1` before EL1's MMU is on: what the architecture wants written
/// as 1 ([`SCTLR`]), and nothing else.
const SCTLR_OFF: u64 = 1 << 11 | 1 << 20 | 1 << 22 | 1 << 23 | 1 << 28 | 1 << 29;

/// What a processor that PSCI starts reads, with its MMU off.
#[repr(C)]
pub struct Start {
    /// The tables it turns its MMU on with, `TTBR0` and `TTBR1`: the first
    /// maps the code here where it is.
    pub low: u64,
    pub high: u64,
    /// The top of its stack, where it goes on, and with what argument.
    pub stack: u64,
    pub entry: u64,
    pub argument: u64,
}

unsafe extern "C" {
    /// Where PSCI starts a processor, with the physical address of its
    /// [`Start`] in `x0`.
    pub fn vk_ap_start();
}

// `vk_start` is where the loader enters the kernel (`link`). It and
// `vk_ap_start` go the same way from `1:` on, with what `x0` to `x4` have:
// the argument, the stack's top, `TTBR0`, `TTBR1`, and where to go on.
//
// The registers written are only those of the exception level the kernel
// leaves behind and those the `*_EL1` names lead to: at EL2 they take EL2's
// meaning once `E2H` is set, which is why it is set first.
global_asm!(
    r#"
    .section .text
    .balign 16
    .globl vk_start
vk_start:
    ldr     x4, ={kernel_entry}
    b       1f
    .globl vk_ap_start
vk_ap_start:
    ldp     x2, x3, [x0, #0]
    ldp     x1, x4, [x0, #16]
    ldr     x0, [x0, #32]
1:
    mrs     x5, CurrentEL
    cmp     x5, #(2 << 2)
    b.ne    4f
    // At EL2. What EL2 keeps from EL1 and programs goes first.
    mov     x5, {icc_sre}
    mrs     x6, id_aa64pfr0_el1
    ubfx    x6, x6, #24, #4
    cbz     x6, 2f
    msr     s3_4_c12_c9_5, x5           // ICC_SRE_EL2
    isb
2:
    msr     cntvoff_el2, xzr
    msr     vttbr_el2, xzr
    msr     hstr_el2, xzr
    mrs     x5, id_aa64mmfr1_el1
    ubfx    x5, x5, #8, #4
    cbz     x5, 3f
    // The Virtualization Host Extensions: the kernel stays here.
    ldr     x5, ={hcr_host}
    msr     hcr_el2, x5
    isb
    b       4f
3:
    // None: EL1 is the kernel's, and EL2 lies unused.
    ldr     x5, ={hcr_rw}
    msr     hcr_el2, x5
    mov     x5, {cnthctl_el1}
    msr     cnthctl_el2, x5
    mov     x5, {cptr_el1}
    msr     cptr_el2, x5
    ldr     x5, ={sctlr_off}
    msr     sctlr_el1, x5
    mov     x5, {spsr_el1h}
    msr     spsr_el2, x5
    adr     x5, 4f
    msr     elr_el2, x5
    eret
4:
    // The same from here on, at EL2 with E2H set or at EL1. Physical
    // addresses are as wide as the processor has them, up to what 4 KiB
    // granules reach without LPA2; ASIDs as many as it has.
    ldr     x5, ={mair}
    msr     mair_el1, x5
    ldr     x5, ={tcr}
    mrs     x6, id_aa64mmfr0_el1
    ubfx    x7, x6, #0, #4
    cmp     x7, #5
    b.ls    5f
    mov     x7, #5
5:
    bfi     x5, x7, #32, #3
    ubfx    x7, x6, #4, #4
    cbz     x7, 6f
    orr     x5, x5, #(1 << 36)
6:
    msr     tcr_el1, x5
    msr     ttbr0_el1, x2
    msr     ttbr1_el1, x3
    isb
    tlbi    vmalle1
    ic      iallu
    dsb     nsh
    isb
    ldr     x5, ={sctlr}
    msr     sctlr_el1, x5
    isb
    mov     sp, x1
    mov     x29, #0
    mov     x30, #0
    br      x4
    .ltorg
"#,
    kernel_entry = sym super::kernel_entry,
    hcr_host = const HCR_HOST,
    hcr_rw = const HCR_RW,
    icc_sre = const ICC_SRE,
    cnthctl_el1 = const CNTHCTL_EL1,
    cptr_el1 = const CPTR_EL1,
    spsr_el1h = const SPSR_EL1H,
    sctlr_off = const SCTLR_OFF,
    mair = const MAIR,
    tcr = const TCR,
    sctlr = const SCTLR,
);
