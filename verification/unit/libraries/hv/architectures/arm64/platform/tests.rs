// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::arm64::platform`.

use super::*;

#[test]
fn a_processor_starts_in_el0_or_el1() {
    for pstate in [0, 4, 5, 0x3C5, 0xF000_03C5] {
        assert!(is_guest_pstate(pstate), "{pstate:#x}");
    }
    // EL2 and EL3, on either stack; AArch32; reserved modes; a bit that
    // has no business being set, such as `IL`.
    for pstate in [8, 9, 0x3C9, 0x3C8, 12, 13, 1, 2, 3, 6, 7, 0x10, 0x13, 1 << 20, 1 << 32] {
        assert!(!is_guest_pstate(pstate), "{pstate:#x}");
    }
}

#[test]
fn msi_results_hold_address_and_data() {
    assert_eq!(msi_result(0x0808_0040, 0), 0x0808_0040);
    let r = msi_result(0x80_0808_0040, 0x41);
    assert_eq!((r & 0xFFFF_FFFF_FFFF, r >> 48), (0x80_0808_0040, 0x41));
}

#[test]
fn psci_calls_are_told_from_the_platforms() {
    assert!(is_psci(psci::CPU_ON) && is_psci(psci::VERSION) && is_psci(psci::SYSTEM_OFF));
    assert!(!is_psci(crate::platform::hypercall::CONSOLE_WRITE));
    assert!(!is_psci(crate::platform::hypercall::FIRMWARE_VARIABLE));
}

#[test]
fn processors_are_numbered_by_their_affinity() {
    for cpu in [0, 1, 15, 16, 17, 63] {
        assert_eq!(cpu_of(affinity_of(cpu)), cpu);
    }
    assert_eq!(affinity_of(17), 0x101);
}
