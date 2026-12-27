// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `iommu::arm64::smmu`.

use core::cell::{Cell, RefCell};
use std::vec::Vec;

use super::*;

/// An SMMU with a queue of 8 entries, whose devices make two events
/// before each access while some are to come. One that finds the queue
/// full is an error, as QEMU's SMMU has it.
struct Smmu {
    entries: RefCell<[[u64; 4]; 8]>,
    filled: Cell<u32>,
    given_back: Cell<u32>,
    errors: Cell<(u32, u32)>,
    interrupts: Cell<u32>,
    to_come: Cell<u64>,
}

impl Smmu {
    fn new(to_come: u64) -> Smmu {
        Smmu {
            entries: RefCell::default(),
            filled: Cell::new(0),
            given_back: Cell::new(0),
            errors: Cell::new((0, 0)),
            interrupts: Cell::new(0),
            to_come: Cell::new(to_come),
        }
    }

    fn events(&self) {
        for _ in 0..2 {
            let Some(left) = self.to_come.get().checked_sub(1) else { return };
            self.to_come.set(left);
            let (at, (noted, acknowledged)) = (self.filled.get(), self.errors.get());
            // Full: the same index, the other wrap bit.
            if at ^ self.given_back.get() == 8 {
                if noted == acknowledged {
                    self.errors.set((noted ^ 4, acknowledged));
                    self.interrupts.update(|n| n + 1);
                }
                continue;
            }
            self.entries.borrow_mut()[at as usize % 8] = [F_TRANSLATION as u64, 0, left, 0];
            self.filled.set((at + 1) % 16);
            if at == self.given_back.get() {
                self.interrupts.update(|n| n + 1);
            }
        }
    }
}

impl Notes for Smmu {
    fn filled(&self) -> u32 {
        self.events();
        // With `OVFLG`, which is not part of the index.
        self.filled.get() | 1 << 31
    }

    fn entry(&self, index: u32) -> [u64; 4] {
        self.events();
        self.entries.borrow()[index as usize]
    }

    fn give_back(&self, taken: u32) {
        self.events();
        self.given_back.set(taken);
    }

    fn errors(&self) -> (u32, u32) {
        self.events();
        self.errors.get()
    }

    fn acknowledge(&self, errors: u32) {
        self.errors.set((self.errors.get().0, errors));
    }
}

#[test]
fn events_are_taken_in_order_until_none_is_left() {
    for count in 1..200 {
        let smmu = Smmu::new(count);
        smmu.events();
        let (mut events, mut seen) = (Events::new(3), Vec::new());
        assert!(events.take(&smmu, || true, |e| seen.push(e.address)));
        assert!(seen.is_sorted_by(|a, b| a > b) && seen[0] == count - 1, "{seen:?}");
        assert_eq!(smmu.to_come.get(), 0);
        // The next one raises the interrupt.
        let raised = smmu.interrupts.replace(0);
        smmu.to_come.set(1);
        smmu.events();
        assert!(raised > 0 && smmu.interrupts.get() == 1, "{count} events");
    }
}

#[test]
fn a_device_that_does_not_stop_is_left_with_its_events() {
    let smmu = Smmu::new(100_000);
    smmu.events();
    let (mut events, mut allowed, mut seen, mut handled) = (Events::new(3), 100, 0, 0);
    // As the kernel does, for each interrupt.
    while handled != smmu.interrupts.get() {
        handled = smmu.interrupts.get();
        let mut admits = || {
            allowed -= 1;
            allowed >= 0
        };
        assert!(!events.take(&smmu, &mut admits, |_| seen += 1));
        (0..100).for_each(|_| smmu.events());
    }
    // The SMMU is quiet although the device goes on.
    assert!(smmu.to_come.get() > 0);
    assert!((50..=100).contains(&seen), "{seen} events taken");
}

#[test]
fn what_devices_say_they_translated_is_checked_where_they_may() {
    let without = Capabilities::read(1 | 2 << 2, 0, 0);
    assert_eq!(without.control(), CR0_SMMUEN | CR0_EVENTQEN | CR0_CMDQEN);
    let with = Capabilities::read(1 | 2 << 2 | 1 << 10, 0, 0);
    assert_eq!(with.control(), without.control() | CR0_ATSCHK);
    // No stream may.
    for ste in [ste_bypass(), ste_abort(), ste_stage2(0x8000_1000, 7, 5)] {
        assert_eq!((ste[1] >> 28) & 3, 0);
    }
}

#[test]
fn capabilities_are_read_as_the_specification_has_them() {
    // Stage 1 and 2, AArch64 tables, coherent, 16-bit VMIDs; 16-bit
    // streams, queues of 2^7 and 2^19; 4 KiB granules, 48 bits.
    let c = Capabilities::read(1 | 1 << 1 | 2 << 2 | 1 << 4 | 1 << 18, 16 | 19 << 16 | 7 << 21, 5 | 1 << 4);
    assert!(c.stage2 && c.coherent && c.vmid16 && c.granule_4k);
    assert_eq!((c.stream_bits, c.event_bits, c.command_bits, c.output_size), (16, 19, 7, 5));
    // A table format of AArch32 alone is no use.
    assert!(!Capabilities::read(1 | 1 << 2, 0, 0).stage2);
}

#[test]
fn a_bypassing_stream_is_valid_and_keeps_its_attributes() {
    let ste = ste_bypass();
    assert_eq!(ste[0] & 0xF, 1 | 4 << 1);
    assert_eq!(ste[1], STE_SHCFG_INCOMING);
}

#[test]
fn a_stream_that_reaches_nothing_aborts() {
    assert_eq!(ste_abort()[0] & 0xF, 1);
}

#[test]
fn a_translated_stream_names_its_tables() {
    // QEMU's: 44 bits' worth, and the input with them.
    assert_eq!((ste_stage2(0x8000_1000, 7, 4)[2] >> 32) & 0x3F, 20);
    assert_eq!((ste_stage2(0x8000_1000, 7, 6)[2] >> 32) & 0x3F, 16);
    let ste = ste_stage2(0x8000_1000, 7, 5);
    assert_eq!(ste[0] & 0xF, 1 | 6 << 1);
    assert_eq!(ste[2] & 0xFFFF, 7);
    assert_eq!((ste[2] >> 32) & 0x3F, 16);
    assert_eq!((ste[2] >> 48) & 7, 5);
    assert_eq!(ste[3], 0x8000_1000);
}

#[test]
fn queues_name_their_address_and_size() {
    assert_eq!(queue_base(0x8000_0000, 8) & 0xFFFF_FFFF, 0x8000_0008);
    assert_eq!(queue_base(0x8000_0000, 8) >> 62, 1);
}

#[test]
fn an_event_says_what_reached_what() {
    let e = event([0x10 | 0x208 << 32, 1 << 35, 0x4000_1000, 0]);
    assert_eq!(e, Event { kind: F_TRANSLATION, stream: 0x208, address: 0x4000_1000, write: true });
}
