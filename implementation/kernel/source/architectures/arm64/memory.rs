// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Memory on ARM64, beyond the translation tables: the layout of the
//! kernel's address space, and the caches.

use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};

use super::cpu::{self, read_register};

/// Physical memory below this is never handed out: only the first page,
/// where it is memory at all, as 0 is no address for a frame.
pub const RESERVED_BELOW: u64 = 0x1000;

/// Physical addresses no driver may map, besides the registers the kernel
/// maps for itself (`kvirt::map_mmio` notes those, its interrupt
/// controllers' among them): nothing else.
pub const RESERVED_MMIO: core::ops::Range<u64> = 0..0;

/// The kernel's window for devices' registers (as on AMD64).
pub const MMIO_BASE: u64 = 0xFFFF_C000_0000_0000;
pub const MMIO_SIZE: u64 = 64 << 30;
/// Where kernel stacks are.
pub const STACKS_BASE: u64 = 0xFFFF_C800_0000_0000;
pub const STACKS_SIZE: u64 = 1 << 39;
/// Where the heap's memory in pieces is (`memory::pieces`).
pub const PIECES_BASE: u64 = 0xFFFF_D000_0000_0000;
pub const PIECES_SIZE: u64 = 1 << 39;

/// Whether the direct map has `phys`: RAM, as devices' registers are not
/// to be fetched from.
pub fn in_direct_map(phys: u64) -> bool {
    super::paging::translate(super::paging::kernel_root(), crate::memory::phys_to_virt(phys)).is_some()
}

/// Fills `len` bytes (a multiple of 16, from a multiple of 16) at `virt`
/// with zeroes.
pub fn zero(virt: u64, len: u64) {
    // SAFETY: the caller's memory, mapped writable at `virt`.
    unsafe {
        asm!(
            "2:",
            "stp xzr, xzr, [{at}], #16",
            "subs {left}, {left}, #16",
            "b.ne 2b",
            at = inout(reg) virt => _,
            left = inout(reg) len => _,
            options(nostack),
        );
    }
}

/// What `CTR_EL0` says of a processor's caches.
mod cache_type {
    /// `IDC`, `DIC`: the data caches need not be cleaned, or the instruction
    /// caches invalidated, for the two to agree.
    pub const IDC: u64 = 1 << 28;
    pub const DIC: u64 = 1 << 29;
    /// `L1Ip`: the instruction caches find a line by its physical address
    /// alone. In others a line of memory can be in several places, one for
    /// each virtual address it was run from, and invalidating it by an
    /// address reaches that address's place only.
    pub const PIPT: u64 = 3 << 14;
    /// `IminLine` and `DminLine`: the smallest line of the instruction and
    /// of the data caches, as a power of two of words.
    const LINES: [u64; 2] = [0xF, 0xF << 16];

    /// The smallest line of the data and of the instruction caches, in
    /// bytes.
    pub const fn lines(ctr: u64) -> (u64, u64) {
        (4 << ((ctr >> 16) & 0xF), 4 << (ctr & 0xF))
    }

    /// Whether invalidating the instruction caches by any address of some
    /// memory reaches all they have of it.
    pub const fn by_address(ctr: u64) -> bool {
        ctr & PIPT == PIPT
    }

    /// What holds for the caches of both of two processors, which may differ:
    /// the smaller lines, and only what both do by themselves.
    pub const fn common(a: u64, b: u64) -> u64 {
        let mut both = a & b & !(PIPT | LINES[0] | LINES[1]) | if by_address(a) { b } else { a } & PIPT;
        let mut i = 0;
        while i < LINES.len() {
            let (a, b) = (a & LINES[i], b & LINES[i]);
            both |= if a < b { a } else { b };
            i += 1;
        }
        both
    }

    // A Cortex-A53's (its instruction caches are not by physical address
    // alone), others', and those of a processor that keeps them alike by
    // itself.
    const _: () = {
        const A53: u64 = 0x8444_8004;
        const PHYSICAL: u64 = 0x8444_C004;
        const ALIKE: u64 = PHYSICAL | IDC | DIC;
        const LONG_LINES: u64 = 0x8445_C005;
        assert!(!by_address(A53) && by_address(PHYSICAL));
        assert!(common(A53, PHYSICAL) == A53 && common(PHYSICAL, A53) == A53);
        assert!(common(ALIKE, ALIKE) == ALIKE && common(ALIKE, PHYSICAL) == PHYSICAL);
        assert!(!by_address(common(ALIKE, A53)) && common(ALIKE, A53) & (IDC | DIC) == 0);
        assert!(lines(PHYSICAL).0 == 64 && lines(PHYSICAL).1 == 64);
        assert!(lines(LONG_LINES).0 == 128 && lines(LONG_LINES).1 == 128);
        assert!(common(LONG_LINES, PHYSICAL) == PHYSICAL && common(PHYSICAL, LONG_LINES) == PHYSICAL);
    };
}

/// What `CTR_EL0` says that holds for every processor that has come up: one
/// makes instructions ready for all of them. 0 as long as none has said,
/// which is the most careful there is.
static CACHES: AtomicU64 = AtomicU64::new(0);

/// Notes this processor's caches (on each, as it comes up).
pub(in crate::architecture) fn note_caches() {
    let mine = read_register!("ctr_el0");
    CACHES.update(Ordering::AcqRel, Ordering::Acquire, |caches| match caches {
        0 => mine,
        _ => cache_type::common(caches, mine),
    });
}

/// Writes back and evicts every cache line of `[virt, virt + len)`, then
/// waits: memory then holds what was written there, and no line of it is
/// left in a cache.
pub fn flush_cache_range(virt: u64, len: u64) {
    let (line, _) = cache_type::lines(CACHES.load(Ordering::Acquire));
    for p in (virt & !(line - 1)..virt + len).step_by(line as usize) {
        // SAFETY: flushing a mapped line changes no data.
        unsafe { asm!("dc civac, {}", in(reg) p, options(nostack, preserves_flags)) };
    }
    // SAFETY: a barrier only orders memory accesses.
    unsafe { asm!("dsb sy", options(nostack, preserves_flags)) };
}

/// Makes the instruction caches see what `[virt, virt + len)` holds, which
/// they would not by themselves: for memory about to be run, whichever
/// processor wrote it, and wherever it is run from. `CTR_EL0` says where the
/// processors need neither step, and where `virt`, which need not be the
/// address it is run from, is enough to name it by.
pub fn sync_instructions(virt: u64, len: u64) {
    let caches = CACHES.load(Ordering::Acquire);
    let (data, instruction) = cache_type::lines(caches);
    if caches & cache_type::IDC == 0 {
        for p in (virt & !(data - 1)..virt + len).step_by(data as usize) {
            // SAFETY: cleaning a mapped line changes no data.
            unsafe { asm!("dc cvau, {}", in(reg) p, options(nostack, preserves_flags)) };
        }
    }
    // SAFETY: barriers only order; invalidating an instruction cache line
    // of a mapped address, or all of them, loses nothing.
    unsafe {
        asm!("dsb ish", options(nostack, preserves_flags));
        if caches & cache_type::DIC == 0 {
            if cache_type::by_address(caches) {
                for p in (virt & !(instruction - 1)..virt + len).step_by(instruction as usize) {
                    asm!("ic ivau, {}", in(reg) p, options(nostack, preserves_flags));
                }
            } else {
                asm!("ic ialluis", options(nostack, preserves_flags));
            }
            asm!("dsb ish", options(nostack, preserves_flags));
        }
        asm!("isb", options(nostack, preserves_flags));
    }
}

/// Temporarily allows supervisor access to user pages (PAN).
///
/// This and [`user_access_end`] are barriers to the compiler: the user
/// accesses between them stay between them.
#[inline]
pub fn user_access_begin() {
    if cpu::features().pan {
        // SAFETY: the processor has PAN.
        unsafe { cpu::set_pan(false) };
    }
}

/// Ends a [`user_access_begin`] section.
#[inline]
pub fn user_access_end() {
    if cpu::features().pan {
        // SAFETY: the processor has PAN.
        unsafe { cpu::set_pan(true) };
    }
}
