// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::arm64::features`.

use super::*;

/// What QEMU's `max` processor shows, a processor with much that
/// guests are not to see.
const PFR0: u64 = 0x1101_0013_1111_2222;
const MMFR0: u64 = 0x1100_1021_0010_5146;
const MMFR1: u64 = 0x0011_1110_2120_2122;

#[test]
fn a_guest_has_only_el0_and_el1_and_no_more_than_it_is_told() {
    let seen = id_register(4, 0, PFR0);
    assert_eq!(seen & 0xF, 1, "64-bit EL0");
    assert_eq!(seen >> 4 & 0xF, 1, "64-bit EL1");
    assert_eq!(seen >> 8 & 0xFF, 0, "no EL2 or EL3");
    assert_eq!(seen >> 24 & 0xF, 1, "the GIC's system registers");
    assert_eq!(seen >> 28 & 0xF, 0, "no RAS");
    assert_eq!(seen >> 32 & 0xF, 0, "no SVE");
}

#[test]
fn what_needs_a_hypervisor_is_hidden() {
    assert_eq!(id_register(4, 1, 0x1234_5678_9ABC_DEF0) >> 8 & 0xF, 0, "no MTE");
    assert_eq!(id_register(6, 1, !0) >> 4 & 0xF, 0, "no pointer authentication");
    assert_eq!(id_register(6, 2, !0) & 0xF, 0, "no WFET");
    assert_eq!(id_register(6, 2, !0) >> 16 & 0xF, 0, "no MOPS");
    let mmfr1 = id_register(7, 1, MMFR1);
    assert_eq!(mmfr1 >> 8 & 0xF, 0, "no VHE");
    assert_eq!(mmfr1 >> 40 & 0xF, 0, "no HCRX_EL2");
    assert_eq!(id_register(7, 0, MMFR0) >> 56, 0, "no fine-grained traps or ECV");
}

#[test]
fn registers_of_what_guests_cannot_have_read_zero() {
    // ID_AA64ZFR0_EL1 and ID_AA64SMFR0_EL1, ID_AA64MMFR3_EL1, and one
    // of AArch32's.
    for (crm, op2) in [(4, 4), (4, 5), (7, 3), (1, 0)] {
        assert_eq!(id_register(crm, op2, !0), 0);
    }
}

#[test]
fn physical_addresses_stop_where_stage_2_does() {
    assert_eq!(id_register(7, 0, MMFR0) & 0xF, 5, "52-bit addresses read as 48");
    assert_eq!(id_register(7, 0, 2) & 0xF, 2, "a narrower processor's stay");
}

#[test]
fn the_debug_architecture_is_the_least_there_is() {
    let seen = id_register(5, 0, !0);
    assert_eq!(seen & 0xF, 6);
    assert_eq!(seen >> 8 & 0xF, 0, "no PMU");
    assert_eq!(seen >> 36 & 0xF, 0xF, "no double lock");
}
