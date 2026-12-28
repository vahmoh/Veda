// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::amd64::cpuid`.

use super::*;

/// An Alder Lake's answers, as far as the tests go.
fn host(leaf: u32, sub: u32) -> [u32; 4] {
    match (leaf, sub) {
        (0, _) => [0x20, 0x756E_6547, 0x6C65_746E, 0x4965_6E69],
        (1, _) => [0x906A3, 0x0080_0800, 0x7FFA_FBFF, 0xBFEB_FBFF],
        (4, 0) => [0xFC00_4121, 0x02C0_003F, 0x3F, 0],
        (4, 4) => [0, 0, 0, 0],
        (7, 0) => [2, 0x239C_A7EB, 0x9840_07BC, 0xFC1C_4410],
        (0xD, 0) => [0x207, 0x340, 0xA88, 0],
        (0xD, 1) => [0xF, 0, 0x1900, 0],
        (0xD, 2) => [0x100, 0x240, 0, 0],
        (0x8000_0000, _) => [0x8000_0008, 0, 0, 0],
        (0x8000_0001, _) => [0, 0, 0x121, 0x2C10_0800],
        (0x8000_0007, _) => [0, 0, 0, 0x100],
        (0x8000_0008, _) => [0x3027, 0, 0, 0],
        _ => [0; 4],
    }
}

fn ctx() -> Context {
    Context { apic_id: 1, cpus: 2, tsc_khz: 2_918_400, osxsave: true, xcr0: 0b111 }
}

#[test]
fn basic_leaves_stop_at_xsave() {
    assert_eq!(guest(0, 0, &ctx(), host)[0], 0xD);
    assert_eq!(guest(0x15, 0, &ctx(), host), [0; 4]);
    assert_eq!(guest(0xA, 0, &ctx(), host), [0; 4]);
}

#[test]
fn the_timer_runs_while_idle() {
    // The always-running APIC timer (whatever the host's leaf says),
    // and none of its thermal and power controls.
    let thermal = |leaf, sub| if leaf == 6 { [0x77, 2, 9, 0] } else { host(leaf, sub) };
    assert_eq!(guest(6, 0, &ctx(), thermal), [ARAT, 0, 0, 0]);
    assert_eq!(guest(6, 0, &ctx(), host), [ARAT, 0, 0, 0]);
}

#[test]
fn leaf_1() {
    let [a, b, c, d] = guest(1, 0, &ctx(), host);
    assert_eq!(a, 0x906A3);
    assert_eq!(b, 0x0102_0800);
    // No VMX, MONITOR or performance capabilities; an x2APIC, the
    // deadline timer and a hypervisor.
    assert_eq!(c & (1 << 5), 0);
    assert_eq!(c & (1 << 3), 0);
    assert_eq!(c & (1 << 15), 0);
    assert_ne!(c & X2APIC, 0);
    assert_ne!(c & TSC_DEADLINE, 0);
    assert_ne!(c & HYPERVISOR, 0);
    assert_ne!(c & OSXSAVE, 0);
    // No machine checks.
    assert_eq!(d & ((1 << 7) | (1 << 14)), 0);
    let quiet = Context { osxsave: false, ..ctx() };
    assert_eq!(guest(1, 0, &quiet, host)[2] & OSXSAVE, 0);
}

#[test]
fn leaf_7_hides_what_guests_cannot_use() {
    let [_, b, c, d] = guest(7, 0, &ctx(), host);
    // No TSC_ADJUST, SGX, PT; no WAITPKG, PKU, LA57; no speculation
    // controls or hybrid flag.
    assert_eq!(b & ((1 << 1) | (1 << 2) | (1 << 25)), 0);
    assert_eq!(c & ((1 << 3) | (1 << 5) | (1 << 16)), 0);
    assert_eq!(d & ((1 << 15) | (1 << 26) | (1 << 29)), 0);
    assert_ne!(b & (1 << 5), 0);
    assert_eq!(guest(7, 1, &ctx(), host), [0; 4]);
}

#[test]
fn topology_is_flat() {
    assert_eq!(guest(0xB, 0, &ctx(), host), [0, 1, 0x100, 1]);
    assert_eq!(guest(0xB, 1, &ctx(), host), [1, 2, 0x201, 1]);
    assert_eq!(guest(0xB, 2, &ctx(), host), [0, 0, 2, 1]);
    let four = Context { cpus: 4, ..ctx() };
    assert_eq!(guest(0xB, 1, &four, host)[0], 2);
    let one = Context { cpus: 1, ..ctx() };
    assert_eq!(guest(0xB, 1, &one, host)[0], 0);
    // Caches shared by as many cores as the guest has.
    assert_eq!(guest(4, 0, &ctx(), host)[0] >> 26, 1);
    assert_eq!(guest(4, 4, &ctx(), host), [0; 4]);
}

#[test]
fn xsave_states() {
    assert_eq!(guest(0xD, 0, &ctx(), host), [0b111, 0x340, 0xA88, 0]);
    // No XSAVEC or XSAVES.
    assert_eq!(guest(0xD, 1, &ctx(), host), [0b101, 0, 0, 0]);
    assert_eq!(guest(0xD, 2, &ctx(), host), [0x100, 0x240, 0, 0]);
    assert_eq!(guest(0xD, 9, &ctx(), host), [0; 4]);
}

#[test]
fn platform_leaves() {
    let [max, b, c, d] = guest(platform::CPUID_SIGNATURE, 0, &ctx(), host);
    assert_eq!(max, platform::CPUID_TIMING);
    assert_eq!([b, c, d], platform::signature_registers());
    assert_eq!(guest(platform::CPUID_PLATFORM, 0, &ctx(), host), [0, 2, 0, 0]);
    assert_eq!(guest(platform::CPUID_TIMING, 0, &ctx(), host), [2_918_400, 2_918_400, 0, 0]);
}

#[test]
fn extended_leaves() {
    assert_eq!(guest(0x8000_0000, 0, &ctx(), host)[0], 0x8000_0008);
    let [_, _, c, d] = guest(0x8000_0001, 0, &ctx(), host);
    assert_eq!(c, 0x121);
    assert_eq!(d, 0x2C10_0800 & EXT1_EDX);
    assert_eq!(guest(0x8000_0007, 0, &ctx(), host), [0, 0, 0, INVARIANT_TSC]);
    assert_eq!(guest(0x8000_0008, 0, &ctx(), host), [0x3027, 0, 0, 0]);
    assert_eq!(guest(0x8000_0009, 0, &ctx(), host), [0; 4]);
}
