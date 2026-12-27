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
#[path = "../../../../../../verification/unit/libraries/hv/architectures/amd64/control/tests.rs"]
mod tests;
