// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::arm64::gic`.

use super::*;

fn with(cpu: u32, f: impl FnOnce(&mut Registers<'_>)) {
    let (mut shared, mut private) = (Shared::new(), Private::default());
    f(&mut Registers { shared: &mut shared, private: &mut private, cpus: 2, cpu });
}

#[test]
fn linux_finds_a_gicv3_of_our_size() {
    with(0, |r| {
        let typer = r.access(GIC_DISTRIBUTOR + 4, Access::Read) as u32;
        assert_eq!(32 * ((typer & 0x1F) + 1), INTIDS as u32);
        assert_eq!(r.access(GIC_DISTRIBUTOR + 0xFFE8, Access::Read) >> 4 & 0xF, 3);
        assert_eq!(r.access(GIC_REDISTRIBUTORS + 0xFFE8, Access::Read) >> 4 & 0xF, 3);
    });
}

#[test]
fn redistributors_say_whose_they_are_and_the_last_says_so() {
    with(0, |r| {
        let first = r.access(GIC_REDISTRIBUTORS + 8, Access::Read);
        let second = r.access(GIC_REDISTRIBUTORS + GIC_REDISTRIBUTOR_SIZE + 8, Access::Read);
        assert_eq!((first >> 32, first & GICR_TYPER_LAST), (0, 0));
        assert_eq!((second >> 32, second & GICR_TYPER_LAST), (1, GICR_TYPER_LAST));
    });
}

#[test]
fn shared_interrupts_turn_on_and_off() {
    with(0, |r| {
        assert!(!r.enabled(40));
        r.access(GIC_DISTRIBUTOR + 0x104, Access::Write(1 << 8));
        assert!(r.enabled(40));
        r.access(GIC_DISTRIBUTOR + 0x184, Access::Write(1 << 8));
        assert!(!r.enabled(40));
    });
}

#[test]
fn private_interrupts_are_a_processors_own() {
    with(1, |r| {
        let own = GIC_REDISTRIBUTORS + GIC_REDISTRIBUTOR_SIZE + 0x1_0100;
        r.access(own, Access::Write(1 << 27));
        assert!(r.enabled(27));
        // The other processor's bank is left alone.
        r.access(GIC_REDISTRIBUTORS + 0x1_0180, Access::Write(1 << 27));
        assert!(r.enabled(27));
    });
}

#[test]
fn what_is_written_reads_back() {
    with(0, |r| {
        let priority = GIC_DISTRIBUTOR + 0x400 + 40;
        r.access(priority, Access::Write(0xA0A0_A0A0));
        assert_eq!(r.access(priority, Access::Read), 0xA0A0_A0A0);
        let route = GIC_DISTRIBUTOR + 0x6000 + 40 * 8;
        r.access(route, Access::Write(0x101));
        assert_eq!(r.access(route, Access::Read), 0x101);
    });
}

#[test]
fn priorities_are_reached_a_byte_at_a_time() {
    with(0, |r| {
        let priority = GIC_DISTRIBUTOR + 0x400 + 41;
        r.access_sized(priority, 1, Access::Write(0xA0));
        assert_eq!(r.access_sized(priority, 1, Access::Read), 0xA0);
        assert_eq!(r.access(GIC_DISTRIBUTOR + 0x400 + 40, Access::Read), 0xA000);
    });
}

#[test]
fn what_is_beyond_the_registers_is_nothing() {
    with(0, |r| {
        assert_eq!(r.access(GIC_DISTRIBUTOR + 0x1000 - 4, Access::Read), 0);
        assert_eq!(r.access(GIC_DISTRIBUTOR + 0x6000 + 8 * INTIDS as u64, Access::Write(1)), 0);
        assert_eq!(r.access(GIC_DISTRIBUTOR + 0x0100 + 4 * 16, Access::Write(1)), 0);
    });
}
