// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a guest has of its processor's control register CR0. It reads what
//! it wrote there, whatever the processor runs it with: the bits that are
//! not its own ([`cr0_mask`]) make it exit when it changes them, and the
//! kernel decides ([`cr0`]).

/// Not write-through, and cache disable.
const NW: u64 = 1 << 29;
const CD: u64 = 1 << 30;

/// The bits of CR0 a guest does not change by itself: those that VMX fixes
/// at 1 (`fixed0`), and those that turn the processor's cache off. VM
/// entries and exits leave the latter as they are, so that the host would
/// go on with the guest's: without a cache.
pub fn cr0_mask(fixed0: u64) -> u64 {
    fixed0 | CD | NW
}

/// What the processor's CR0 is while it runs a guest that wrote `value`:
/// with the bits that VMX fixes at 1 (`fixed0`) and none it fixes at 0 (not
/// in `fixed1`), and its cache on.
pub fn cr0(value: u64, fixed0: u64, fixed1: u64) -> u64 {
    (value | fixed0) & fixed1 & !(CD | NW)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PE, NE and PG, as Intel's processors fix them.
    const FIXED0: u64 = 0x8000_0021;
    const FIXED1: u64 = 0xFFFF_FFFF;

    #[test]
    fn a_guest_never_turns_the_processors_cache_off() {
        // Linux's CR0_STATE, as it is and with the cache off.
        let linux = 0x8005_0033;
        for value in [linux, linux | CD, linux | NW, linux | CD | NW] {
            assert_eq!(cr0(value, FIXED0, FIXED1), linux);
        }
        // It cannot do so without the kernel either, nor see it.
        assert_eq!(cr0_mask(FIXED0) & (CD | NW), CD | NW);
    }

    #[test]
    fn what_vmx_fixes_stays_and_the_rest_is_the_guests() {
        assert_eq!(cr0(0, FIXED0, FIXED1), FIXED0);
        assert_eq!(cr0(u64::MAX, FIXED0, FIXED1), FIXED1 & !(CD | NW));
        // MP, EM, TS, WP and AM.
        let own = 1 << 1 | 1 << 2 | 1 << 3 | 1 << 16 | 1 << 18;
        assert_eq!(cr0(own, FIXED0, FIXED1), own | FIXED0);
        assert_eq!(cr0_mask(FIXED0), FIXED0 | CD | NW);
    }
}
