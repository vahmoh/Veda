// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! Each CPU's timer: its local APIC's, which fires once, at a TSC value
//! (TSC-deadline mode) or after a delay (one-shot mode).
//!
//! A virtual processor whose guest's timer ends first borrows it, on a
//! vector of its own, for as long as the guest runs (SVM has no preemption
//! timer of its own).

use core::sync::atomic::Ordering;

use super::{apic, idt, percpu};

/// The shortest delay the timer is armed with for a guest.
const SOONEST_NS: u64 = 1_000;

/// Arms this CPU's timer to interrupt at monotonic time `deadline_ns`;
/// `now_ns` is the time now (before the deadline).
pub fn arm(deadline_ns: u64, now_ns: u64) {
    percpu::current().host_timer_deadline_ns.store(deadline_ns, Ordering::Relaxed);
    apic::arm_timer(crate::time::ticks_at(deadline_ns), deadline_ns - now_ns);
}

/// Arms this CPU's timer for a guest's, due when the counter reaches
/// `deadline`, if that comes before the kernel's (not otherwise, even once
/// the kernel's is due): the interrupt only makes the guest exit. Whether it
/// did: [`restore`] then gives the kernel's back once the guest has exited.
/// With interrupts off.
pub(in crate::architecture) fn arm_for_guest(deadline: u64) -> bool {
    let kernel = percpu::current().host_timer_deadline_ns.load(Ordering::Relaxed);
    let now = crate::time::now_ns();
    let at = crate::time::monotonic_ns_at(deadline);
    if at >= kernel {
        return false;
    }
    apic::arm_timer_vector(idt::VCPU_TIMER_VECTOR, deadline, at.saturating_sub(now).max(SOONEST_NS));
    true
}

/// Arms this CPU's timer for the kernel again, after [`arm_for_guest`]: at
/// once, if it was due meanwhile.
pub(in crate::architecture) fn restore() {
    let kernel = percpu::current().host_timer_deadline_ns.load(Ordering::Relaxed);
    if kernel == u64::MAX {
        return;
    }
    let now = crate::time::now_ns();
    apic::arm_timer_vector(
        idt::TIMER_VECTOR,
        crate::time::ticks_at(kernel),
        kernel.saturating_sub(now).max(SOONEST_NS),
    );
}
