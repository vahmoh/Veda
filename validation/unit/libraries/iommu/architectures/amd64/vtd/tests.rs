// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `iommu::amd64::vtd`.

use core::cell::{Cell, RefCell};
use std::vec::Vec;

use super::*;

/// A unit as its fault registers show it (chapter 7 of the
/// specification): four fault recording registers, filled in turn. A
/// fault raises the interrupt only if the unit noted nothing before.
struct Unit {
    records: RefCell<[[u64; 2]; 4]>,
    next: Cell<usize>,
    /// `PFO`, and the first record of `FSTS`.
    overflow: Cell<bool>,
    first: Cell<usize>,
    interrupts: Cell<u32>,
    /// Faults that devices still make: two before each access.
    to_come: Cell<u32>,
}

const RECORDS: usize = 0x220;

impl Unit {
    fn new(to_come: u32) -> Unit {
        Unit {
            records: RefCell::default(),
            next: Cell::new(0),
            overflow: Cell::new(false),
            first: Cell::new(0),
            interrupts: Cell::new(0),
            to_come: Cell::new(to_come),
        }
    }

    fn holds(&self) -> usize {
        self.records.borrow().iter().filter(|r| r[1] >> 63 != 0).count()
    }

    /// Devices make two faults, if as many are still to come.
    fn faults(&self) {
        self.fault();
        self.fault();
    }

    /// A device makes a fault, if one is still to come.
    fn fault(&self) {
        let Some(left) = self.to_come.get().checked_sub(1) else { return };
        self.to_come.set(left);
        if self.overflow.get() {
            return;
        }
        let (held, at) = (self.holds(), self.next.get());
        if self.records.borrow()[at][1] >> 63 != 0 {
            self.overflow.set(true);
            return;
        }
        self.records.borrow_mut()[at] = [(left as u64) << 12, 1 << 63 | 5 << 32 | 0x18];
        self.next.set((at + 1) % 4);
        if held == 0 {
            self.first.set(at);
            self.interrupts.set(self.interrupts.get() + 1);
        }
    }
}

impl Registers for Unit {
    fn read32(&self, register: usize) -> u32 {
        assert_eq!(register, reg::FSTS);
        self.faults();
        let held = if self.holds() > 0 { fsts::PPF } else { 0 };
        held | self.overflow.get() as u32 | (self.first.get() as u32) << 8
    }

    fn read64(&self, register: usize) -> u64 {
        self.faults();
        self.records.borrow()[(register - RECORDS) / 16][register % 16 / 8]
    }

    fn write32(&self, register: usize, value: u32) {
        self.faults();
        if register == reg::FSTS {
            self.overflow.set(self.overflow.get() && value & fsts::PFO == 0);
        } else {
            assert_eq!((register % 16, value), (12, 1 << 31));
            self.records.borrow_mut()[(register - RECORDS) / 16] = [0, 0];
        }
    }
}

#[test]
fn a_device_that_does_not_stop_is_left_with_its_faults() {
    let unit = Unit::new(100_000);
    unit.fault();
    let (mut allowed, mut reported, mut handled) = (100, 0, 0);
    // As the kernel does, for each interrupt.
    while handled != unit.interrupts.get() {
        handled = unit.interrupts.get();
        let mut admits = || {
            allowed -= 1;
            allowed >= 0
        };
        assert!(!take_faults(&unit, (RECORDS, 4), &mut admits, |_| reported += 1));
        (0..100).for_each(|_| unit.faults());
    }
    // The unit is quiet although the device goes on: it holds a fault.
    assert!(unit.holds() > 0 && unit.to_come.get() > 0);
    assert!((50..=100).contains(&reported), "{reported} faults taken");
}

#[test]
fn faults_that_come_meanwhile_are_taken_too() {
    for faults in 1..200 {
        let unit = Unit::new(faults);
        unit.fault();
        let mut reported = Vec::new();
        assert!(take_faults(&unit, (RECORDS, 4), || true, |f| reported.push(f.address)));
        assert!(!reported.is_empty());
        // It holds nothing and has noted nothing: the next fault raises
        // the interrupt.
        assert_eq!((unit.holds(), unit.overflow.get()), (0, false), "{faults} faults");
        assert_eq!(unit.to_come.get(), 0);
        let raised = unit.interrupts.get();
        unit.to_come.set(1);
        unit.fault();
        assert_eq!(unit.interrupts.get(), raised + 1, "{faults} faults");
    }
}

#[test]
fn a_unit_that_shows_no_fault_it_says_it_holds_is_left() {
    struct Odd;
    impl Registers for Odd {
        fn read32(&self, _: usize) -> u32 {
            fsts::PPF
        }
        fn read64(&self, _: usize) -> u64 {
            0
        }
        fn write32(&self, _: usize, _: u32) {}
    }
    assert!(!take_faults(&Odd, (RECORDS, 4), || true, |_| ()));
    // So is one whose error stays.
    struct Stuck;
    impl Registers for Stuck {
        fn read32(&self, _: usize) -> u32 {
            fsts::IQE
        }
        fn read64(&self, _: usize) -> u64 {
            0
        }
        fn write32(&self, _: usize, _: u32) {}
    }
    let mut allowed = 10;
    let mut admits = || {
        allowed -= 1;
        allowed >= 0
    };
    assert!(!take_faults(&Stuck, (RECORDS, 4), &mut admits, |_| ()));
}

#[test]
fn capabilities() {
    // Domains 2^16, four-level tables.
    let cap = Cap(0x0026_0406);
    assert_eq!(cap.domains(), 65536);
    assert!(!cap.caching_mode());
    assert_eq!(cap.sagaw(), 4);
    assert_eq!(levels(cap.sagaw()), Some((4, 2)));
    assert_eq!(levels(Cap(0x2 << 8).sagaw()), Some((3, 1)));
    assert_eq!(levels(0), None);
    let ecap = Ecap(0xF0_0F5E);
    assert!(!ecap.coherent());
    assert!(ecap.queued_invalidation());
    assert!(ecap.interrupt_remapping());
    assert!(ecap.extended_interrupt_mode());
    assert!(ecap.pass_through());
}

#[test]
fn entries() {
    assert_eq!(root_entry(0x5000), [0x5001, 0]);
    assert_eq!(context_entry(Translation::PassThrough, 1, 2), [0b1001, 0x102]);
    assert_eq!(context_entry(Translation::Tables(0x7000), 3, 1), [0x7001, 0x301]);
}

#[test]
fn interrupt_remapping() {
    let e = Irte { vector: 0x51, destination: 0x103, level: false, source: Some(0x0218) };
    assert_eq!(e.encode(true), [0x0000_0103_0051_0001, 0x4_0218]);
    assert_eq!(e.encode(false)[0], 0x0000_0300_0051_0001);
    let level = Irte { level: true, source: None, ..e };
    assert_eq!(level.encode(true), [0x0000_0103_0051_0011, 0]);
    // Entry 0x8005: the 16th bit of the handle goes in bit 2.
    assert_eq!(msi_message(5), (0xFEE0_00B0, 0));
    assert_eq!(msi_message(0x8005), (0xFEE0_00B4, 0));
    let rte = ioapic_entry(0x8003, 0x31, true, true, false);
    assert_eq!(rte, 0x31 | (1 << 11) | (1 << 13) | (1 << 15) | (1 << 48) | (3 << 49));
    assert_eq!(irta(0x9000, 7, true), 0x9807);
}

#[test]
fn context_states() {
    assert_eq!(context_state([0, 0]), None);
    assert_eq!(context_state(context_entry(Translation::PassThrough, 1, 2)), Some(Translation::PassThrough));
    let guest = context_entry(Translation::Tables(0x7000), 3, 1);
    assert_eq!(context_state(guest), Some(Translation::Tables(0x7000)));
}

#[test]
fn faults() {
    // Four fault recording registers, at 0x220 (offset 0x22 in 16s).
    let cap = Cap((0x22 << 24) | (3 << 40));
    assert_eq!(cap.fault_records(), (0x220, 4));
    assert!(!cap.rwbf());
    assert_eq!(Fault::from_record([0x1234_5000, 0x0000_0005_0000_0018]), None);
    // A write to 0x12345000 by 00:03.0 that the domain does not allow.
    let write = Fault::from_record([0x1234_5678, (1 << 63) | (0x5 << 32) | 0x0018]).unwrap();
    assert_eq!(write, Fault { source: 0x18, reason: 5, read: false, address: 0x1234_5000 });
    assert!(!write.is_interrupt());
    let read = Fault::from_record([0x9000, (1 << 63) | (1 << 62) | (0x6 << 32) | 0x0018]).unwrap();
    assert!(read.read);
    // An interrupt from 00:03.0 through entry 0x51, which is another's.
    let irq = Fault::from_record([0x51 << 48, (1 << 63) | (0x26 << 32) | 0x0018]).unwrap();
    assert!(irq.is_interrupt());
    assert_eq!((irq.address, irq.read), (0x51, false));
    assert_eq!(fault_reason(0x26), "the device may not raise this interrupt");
    assert_eq!(fsts::first_record(0x0000_0302), 3);
}

#[test]
fn descriptors() {
    assert_eq!(desc::context_device(2, 0x0218), [0x0218_0002_0031, 0]);
    assert_eq!(desc::iotlb_domain(2), [0x0002_00E2, 0]);
    assert_eq!(desc::interrupt_entry(9), [0x9_0000_0014, 0]);
    assert_eq!(desc::wait(0x1000, 1), [0x1_0000_0065, 0x1000]);
}
