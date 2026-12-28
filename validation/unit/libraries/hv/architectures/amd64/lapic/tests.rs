// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::amd64::lapic`.

use super::*;

fn enabled(id: u32) -> Lapic {
    let mut a = Lapic::new(id);
    assert_eq!(a.write(SVR, 0x1FF, 0), Write::Done);
    a
}

#[test]
fn identity() {
    let a = Lapic::new(0x23);
    assert_eq!(a.read(ID, 0), Some(0x23));
    // Cluster 2, member 3.
    assert_eq!(a.read(LDR, 0), Some(0x2_0008));
    assert_eq!(a.read(VERSION, 0), Some(0x5_0014));
    // xAPIC-only registers and write-only ones cannot be read.
    assert_eq!(a.read(0x809, 0), None);
    assert_eq!(a.read(EOI, 0), None);
    assert_eq!(a.read(SELF_IPI, 0), None);
}

#[test]
fn disabled_apic_takes_no_interrupts() {
    let mut a = Lapic::new(0);
    a.request(0x40);
    assert_eq!(a.pending(), None);
    assert_eq!(a.write(SVR, 0x1FF, 0), Write::Done);
    assert_eq!(a.pending(), Some(0x40));
}

#[test]
fn priorities() {
    let mut a = enabled(0);
    a.request(0x41);
    a.request(0x62);
    a.request(0x30);
    assert_eq!(a.acknowledge(), Some(0x62));
    // 0x41 is of a lower class than 0x62, in service.
    assert_eq!(a.pending(), None);
    assert_eq!(a.read(PPR, 0), Some(0x60));
    assert_eq!(a.write(EOI, 0, 0), Write::Done);
    assert_eq!(a.acknowledge(), Some(0x41));
    // A task priority holds back interrupts of its class and below.
    assert_eq!(a.write(EOI, 0, 0), Write::Done);
    assert_eq!(a.write(TPR, 0x30, 0), Write::Done);
    assert_eq!(a.pending(), None);
    assert_eq!(a.write(TPR, 0x20, 0), Write::Done);
    assert_eq!(a.acknowledge(), Some(0x30));
    assert_eq!(a.read(ISR + 1, 0), Some(1 << 16));
    assert_eq!(a.write(EOI, 0, 0), Write::Done);
    assert_eq!(a.read(ISR + 1, 0), Some(0));
    // EOI takes no value but 0.
    assert_eq!(a.write(EOI, 1, 0), Write::Refused);
}

#[test]
fn level_triggered_interrupts_report_their_end() {
    let mut a = enabled(0);
    a.request_level(0x51);
    a.request(0x40);
    assert_eq!(a.read(TMR + 2, 0), Some(1 << 17));
    assert_eq!(a.acknowledge(), Some(0x51));
    // Ending it says so, once; an edge's end says nothing.
    assert_eq!(a.write(EOI, 0, 0), Write::EndOfLevel(0x51));
    assert_eq!(a.read(TMR + 2, 0), Some(0));
    assert_eq!(a.acknowledge(), Some(0x40));
    assert_eq!(a.write(EOI, 0, 0), Write::Done);
    assert_eq!(a.write(EOI, 0, 0), Write::Done);
    // An edge on a vector that was level makes it an edge again.
    a.request_level(0x60);
    a.request(0x60);
    assert_eq!(a.acknowledge(), Some(0x60));
    assert_eq!(a.write(EOI, 0, 0), Write::Done);
}

#[test]
fn illegal_vectors_are_reported() {
    let mut a = enabled(0);
    a.request(5);
    assert_eq!(a.pending(), None);
    assert_eq!(a.write(ICR, 0x0000_0001_0000_000A, 0), Write::Done);
    // The error register shows what happened once written.
    assert_eq!(a.read(ESR, 0), Some(0));
    assert_eq!(a.write(ESR, 0, 0), Write::Done);
    assert_eq!(a.read(ESR, 0), Some((ESR_SEND_ILLEGAL | ESR_RECEIVE_ILLEGAL) as u64));
    assert_eq!(a.write(ESR, 0, 0), Write::Done);
    assert_eq!(a.read(ESR, 0), Some(0));
}

#[test]
fn inter_processor_interrupts() {
    let mut a = enabled(1);
    let ipi = |a: &mut Lapic, v: u64| match a.write(ICR, v, 0) {
        Write::Ipi(i) => i,
        w => panic!("{w:?}"),
    };
    assert_eq!(
        ipi(&mut a, 0x0000_0003_0000_00F0),
        Ipi { delivery: Delivery::Fixed(0xF0), destination: Destination::Physical(3) }
    );
    assert_eq!(ipi(&mut a, 0x000C_00FD), Ipi { delivery: Delivery::Fixed(0xFD), destination: Destination::AllButSelf });
    assert_eq!(ipi(&mut a, 0x0008_0400), Ipi { delivery: Delivery::Nmi, destination: Destination::All });
    assert_eq!(
        ipi(&mut a, 0x0001_0003_0000_0800 | 0x31),
        Ipi { delivery: Delivery::Fixed(0x31), destination: Destination::Logical(0x1_0003) }
    );
    assert_eq!(ipi(&mut a, 0x0000_0002_0000_0500).delivery, Delivery::Unsupported(5));
    assert_eq!(a.read(ICR, 0), Some(0x0000_0002_0000_0500));
    // Self IPIs land at once.
    assert_eq!(a.write(SELF_IPI, 0x55, 0), Write::Done);
    assert_eq!(a.pending(), Some(0x55));
}

#[test]
fn destinations() {
    let a = Lapic::new(0x13);
    assert!(a.is_destination(Destination::Physical(0x13), false));
    assert!(a.is_destination(Destination::Physical(u32::MAX), false));
    assert!(!a.is_destination(Destination::Physical(0x12), false));
    // Cluster 1, member 3.
    assert!(a.is_destination(Destination::Logical(0x1_0008), false));
    assert!(!a.is_destination(Destination::Logical(0x2_0008), false));
    assert!(!a.is_destination(Destination::Logical(0x1_0004), false));
    assert!(a.is_destination(Destination::AllButSelf, false));
    assert!(!a.is_destination(Destination::AllButSelf, true));
    assert!(a.is_destination(Destination::SelfOnly, true));
}

#[test]
fn one_shot_timer() {
    let mut a = enabled(0);
    // Vector 0xEC, one-shot, divide by 16.
    assert_eq!(a.write(LVT_TIMER, 0xEC, 0), Write::Done);
    assert_eq!(a.write(TIMER_DIVIDE, 3, 0), Write::Done);
    assert_eq!(a.write(TIMER_INITIAL, 100, 1000), Write::Done);
    assert_eq!(a.timer_deadline(), Some(1000 + 1600));
    assert_eq!(a.read(TIMER_CURRENT, 1800), Some(50));
    a.expire_timer(2599);
    assert_eq!(a.pending(), None);
    a.expire_timer(2600);
    assert_eq!(a.pending(), Some(0xEC));
    assert_eq!(a.timer_deadline(), None);
    assert_eq!(a.read(TIMER_CURRENT, 3000), Some(0));
}

#[test]
fn periodic_timer_keeps_its_rhythm() {
    let mut a = enabled(0);
    assert_eq!(a.write(TIMER_DIVIDE, 0xB, 0), Write::Done);
    assert_eq!(a.write(LVT_TIMER, (1 << 17) | 0xEC, 0), Write::Done);
    assert_eq!(a.write(TIMER_INITIAL, 1000, 0), Write::Done);
    a.expire_timer(1003);
    assert_eq!(a.timer_deadline(), Some(2000));
    // Late by more than a period: the next one after now.
    a.expire_timer(4500);
    assert_eq!(a.timer_deadline(), Some(5000));
}

#[test]
fn deadline_timer() {
    let mut a = enabled(0);
    // Not in deadline mode: the deadline is ignored.
    assert_eq!(a.write(MSR_TSC_DEADLINE, 500, 0), Write::Done);
    assert_eq!(a.timer_deadline(), None);
    assert_eq!(a.write(LVT_TIMER, (2 << 17) | 0xEC, 0), Write::Done);
    assert_eq!(a.write(MSR_TSC_DEADLINE, 500, 0), Write::Done);
    assert_eq!(a.read(MSR_TSC_DEADLINE, 0), Some(500));
    // The initial count does nothing in this mode.
    assert_eq!(a.write(TIMER_INITIAL, 7, 0), Write::Done);
    assert_eq!(a.timer_deadline(), Some(500));
    a.expire_timer(600);
    assert_eq!(a.pending(), Some(0xEC));
    assert_eq!(a.read(MSR_TSC_DEADLINE, 0), Some(0));
    // Writing 0 disarms; changing mode too.
    assert_eq!(a.write(MSR_TSC_DEADLINE, 900, 0), Write::Done);
    assert_eq!(a.write(MSR_TSC_DEADLINE, 0, 0), Write::Done);
    assert_eq!(a.timer_deadline(), None);
    assert_eq!(a.write(MSR_TSC_DEADLINE, 900, 0), Write::Done);
    assert_eq!(a.write(LVT_TIMER, 0xEC, 0), Write::Done);
    assert_eq!(a.timer_deadline(), None);
}

#[test]
fn a_halted_processor_waits_only_for_a_timer_that_wakes_it() {
    let mut a = enabled(0);
    assert_eq!(a.timer_wakes_at(), None);
    // Periodic, with vector 0x40.
    assert_eq!(a.write(LVT_TIMER, (1 << 17) | 0x40, 0), Write::Done);
    assert_eq!(a.write(TIMER_DIVIDE, 0xB, 0), Write::Done);
    assert_eq!(a.write(TIMER_INITIAL, 1, 1000), Write::Done);
    assert_eq!(a.timer_wakes_at(), Some(1001));
    // Held back by the task priority: its class and those above it.
    for (tpr, wakes) in [(0x3F, true), (0x40, false), (0xE0, false), (0, true)] {
        assert_eq!(a.write(TPR, tpr, 0), Write::Done);
        assert_eq!(a.timer_wakes_at(), wakes.then_some(1001), "{tpr:#x}");
    }
    // The processor has its interrupt, which it has yet to take; then
    // held back by the one in service, until that is ended.
    a.expire_timer(1001);
    assert_eq!((a.pending(), a.timer_deadline(), a.timer_wakes_at()), (Some(0x40), Some(1002), None));
    assert_eq!(a.acknowledge(), Some(0x40));
    assert_eq!((a.timer_deadline(), a.timer_wakes_at()), (Some(1002), None));
    assert_eq!(a.write(EOI, 0, 0), Write::Done);
    assert_eq!(a.timer_wakes_at(), Some(1002));
    // Masked; with a vector there is no interrupt for; and with the
    // whole APIC off.
    for entry in [LVT_MASKED | 0x40, 0x0F] {
        assert_eq!(a.write(LVT_TIMER, (1 << 17 | entry) as u64, 0), Write::Done);
        assert_eq!((a.timer_deadline(), a.timer_wakes_at()), (Some(1002), None), "{entry:#x}");
    }
    assert_eq!(a.write(LVT_TIMER, (1 << 17) | 0x40, 0), Write::Done);
    assert_eq!(a.timer_wakes_at(), Some(1002));
    assert_eq!(a.write(SVR, 0xFF, 0), Write::Done);
    assert_eq!(a.timer_wakes_at(), None);
}

/// A timer that could not wake the guest ([`Lapic::timer_wakes_at`]) ran
/// out by the time the guest writes a register: what comes of it is what
/// the registers said then.
#[test]
fn a_timer_that_ran_out_unseen_is_not_what_a_later_write_makes_of_it() {
    // One-shot, vector 0x40, which runs out at 1001.
    let armed = |entry: u32| {
        let mut a = enabled(0);
        assert_eq!(a.write(LVT_TIMER, entry as u64, 0), Write::Done);
        assert_eq!(a.write(TIMER_DIVIDE, 0xB, 0), Write::Done);
        assert_eq!(a.write(TIMER_INITIAL, 1, 1000), Write::Done);
        a
    };
    // Masked then, it brought no interrupt, and brings none unmasked.
    let mut a = armed(LVT_MASKED | 0x40);
    assert_eq!(a.write(LVT_TIMER, 0x40, 2000), Write::Done);
    a.expire_timer(2000);
    assert_eq!((a.pending(), a.timer_deadline()), (None, None));
    // Held back then, its interrupt waits, though the timer is started
    // again, masked or stopped before it can be taken.
    for (register, value) in [(TIMER_INITIAL, 5000), (LVT_TIMER, (LVT_MASKED | 0x40) as u64), (TIMER_INITIAL, 0)] {
        let mut a = armed(0x40);
        assert_eq!(a.write(TPR, 0x40, 1000), Write::Done);
        assert_eq!(a.write(register, value, 2000), Write::Done);
        assert_eq!(a.pending(), None);
        assert_eq!(a.write(TPR, 0, 2000), Write::Done);
        assert_eq!(a.pending(), Some(0x40), "{register:#x} = {value:#x}");
    }
}

#[test]
fn masked_timer_fires_quietly() {
    let mut a = enabled(0);
    assert_eq!(a.write(LVT_TIMER, (LVT_MASKED | 0xEC) as u64, 0), Write::Done);
    assert_eq!(a.write(TIMER_INITIAL, 10, 0), Write::Done);
    a.expire_timer(100);
    assert_eq!(a.pending(), None);
    assert_eq!(a.timer_deadline(), None);
}

#[test]
fn software_disable_masks_local_interrupts() {
    let mut a = enabled(0);
    assert_eq!(a.write(LVT_TIMER, 0xEC, 0), Write::Done);
    assert_eq!(a.write(SVR, 0xFF, 0), Write::Done);
    assert_eq!(a.read(LVT_TIMER, 0), Some((LVT_MASKED | 0xEC) as u64));
    assert_eq!(a.write(LVT_TIMER, 0xEC, 0), Write::Done);
    assert_eq!(a.read(LVT_TIMER, 0), Some((LVT_MASKED | 0xEC) as u64));
}

#[test]
fn reserved_bits_are_refused() {
    let mut a = enabled(0);
    assert_eq!(a.write(TPR, 0x100, 0), Write::Refused);
    assert_eq!(a.write(SVR, 1 << 12, 0), Write::Refused);
    assert_eq!(a.write(TIMER_DIVIDE, 4, 0), Write::Refused);
    assert_eq!(a.write(LVT_TIMER, 1 << 32, 0), Write::Refused);
    assert_eq!(a.write(SELF_IPI, 0x100, 0), Write::Refused);
    assert_eq!(a.write(ID, 0, 0), Write::Refused);
    assert_eq!(a.write(0x831, 0, 0), Write::Refused);
    // The ICR's, but for its delivery status, which is ignored.
    for reserved in [1 << 13, 1 << 16, 1 << 17, 1 << 20, 1 << 31] {
        assert_eq!(a.write(ICR, reserved | 0x40, 0), Write::Refused, "{reserved:#x}");
    }
    let ipi = Ipi { delivery: Delivery::Fixed(0x40), destination: Destination::Physical(0) };
    assert_eq!(a.write(ICR, 1 << 12 | 0x40, 0), Write::Ipi(ipi));
    assert_eq!(a.read(ICR, 0), Some(0x40));
    // A local vector table entry keeps the bits it has.
    assert_eq!(a.write(LVT_ERROR, 1 << 12 | 0xFE, 0), Write::Done);
    assert_eq!(a.read(LVT_ERROR, 0), Some(0xFE));
}
