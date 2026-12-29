// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `iommu::amd64::amdvi`.

use core::cell::{Cell, RefCell};
use std::vec::Vec;

use super::*;

/// A unit as its event log shows it (chapters 2 and 3 of the
/// specification): a log of 256 entries, which it stops filling once it
/// overflows. Its interrupt comes only as the status bit is set, or, as
/// QEMU's does, for each event.
struct Unit {
    entries: RefCell<[[u32; 4]; RING_ENTRIES]>,
    head: Cell<u64>,
    tail: Cell<u64>,
    status: Cell<u64>,
    interrupt_on: Cell<bool>,
    each_event: bool,
    interrupts: Cell<u32>,
    /// Events that devices still make: two before each access.
    to_come: Cell<u32>,
}

impl Unit {
    fn new(to_come: u32, each_event: bool) -> Unit {
        Unit {
            entries: RefCell::new([[0; 4]; RING_ENTRIES]),
            head: Cell::new(0),
            tail: Cell::new(0),
            status: Cell::new(0),
            interrupt_on: Cell::new(true),
            each_event,
            interrupts: Cell::new(0),
            to_come: Cell::new(to_come),
        }
    }

    fn raise(&self, bit: u64) {
        let was_set = self.status.get() & bit != 0;
        self.status.set(self.status.get() | bit);
        if self.interrupt_on.get() && (self.each_event || !was_set) {
            self.interrupts.set(self.interrupts.get() + 1);
        }
    }

    /// A device makes an event, if one is still to come.
    fn event(&self) {
        let Some(left) = self.to_come.get().checked_sub(1) else { return };
        self.to_come.set(left);
        if self.status.get() & status::EVENT_OVERFLOW != 0 {
            return;
        }
        let (tail, next) = (self.tail.get(), (self.tail.get() + 16) % (RING_ENTRIES as u64 * 16));
        if next == self.head.get() {
            self.raise(status::EVENT_OVERFLOW);
            return;
        }
        self.entries.borrow_mut()[tail as usize / 16] = [0x200, (IO_PAGE_FAULT as u32) << 28, left, 0];
        self.tail.set(next);
        self.raise(status::EVENT_LOG_INTERRUPT);
    }

    fn events(&self) {
        self.event();
        self.event();
    }

    fn empty(&self) -> bool {
        self.head.get() == self.tail.get()
    }
}

impl EventLog for Unit {
    fn status(&self) -> u64 {
        self.events();
        self.status.get()
    }

    fn clear_status(&self, bits: u64) {
        self.events();
        self.status.set(self.status.get() & !bits);
    }

    fn head(&self) -> u64 {
        self.events();
        self.head.get()
    }

    fn tail(&self) -> u64 {
        self.events();
        self.tail.get()
    }

    fn set_head(&self, head: u64) {
        self.events();
        self.head.set(head);
    }

    fn take_entry(&self, offset: u64) -> [u32; 4] {
        self.events();
        core::mem::take(&mut self.entries.borrow_mut()[offset as usize / 16])
    }

    fn restart(&self) {
        self.head.set(0);
        self.tail.set(0);
        self.status.set(self.status.get() & !(status::EVENT_OVERFLOW | status::EVENT_LOG_INTERRUPT));
        self.events();
    }

    fn set_interrupt(&self, on: bool) -> bool {
        self.events();
        self.interrupt_on.replace(on) != on
    }
}

#[test]
fn logged_events_are_taken_until_none_is_left() {
    for each_event in [false, true] {
        for count in 1..1000 {
            let unit = Unit::new(count, each_event);
            unit.event();
            let mut seen = Vec::new();
            assert!(take_events(&unit, || true, |e| seen.push(e.address)));
            assert!(seen.is_sorted_by(|a, b| a > b) && seen[0] == u64::from(count) - 1, "{seen:?}");
            assert_eq!((unit.empty(), unit.status.get(), unit.to_come.get()), (true, 0, 0), "{count} events");
            // The next one raises the interrupt.
            let raised = unit.interrupts.get();
            unit.to_come.set(1);
            unit.event();
            assert_eq!(unit.interrupts.get(), raised + 1, "{count} events");
        }
    }
}

#[test]
fn a_device_that_does_not_stop_is_left_with_its_events() {
    for each_event in [false, true] {
        let unit = Unit::new(100_000, each_event);
        unit.event();
        let (mut reported, mut allowed) = (0, 100);
        let mut admits = || {
            allowed -= 1;
            allowed >= 0
        };
        assert!(!take_events(&unit, &mut admits, |_| reported += 1));
        assert!((50..=100).contains(&reported), "{reported} events taken");
        // The unit is quiet although the device goes on.
        let raised = unit.interrupts.get();
        (0..1000).for_each(|_| unit.events());
        assert_eq!(unit.interrupts.get(), raised);
        assert!(unit.to_come.get() > 0 && !unit.empty());
        // Once there is time again, the log is emptied and started again,
        // and the interrupt is back on.
        unit.to_come.set(0);
        assert!(take_events(&unit, || true, |_| ()));
        assert!(unit.empty() && unit.status.get() == 0 && unit.interrupt_on.get());
    }
}

#[test]
fn a_unit_whose_status_does_not_clear_is_left() {
    struct Stuck(u64);
    impl EventLog for Stuck {
        fn status(&self) -> u64 {
            self.0
        }
        fn clear_status(&self, _: u64) {}
        fn head(&self) -> u64 {
            0
        }
        fn tail(&self) -> u64 {
            0
        }
        fn set_head(&self, _: u64) {}
        fn take_entry(&self, _: u64) -> [u32; 4] {
            [0; 4]
        }
        fn restart(&self) {}
        fn set_interrupt(&self, _: bool) -> bool {
            false
        }
    }
    for status in [status::EVENT_LOG_INTERRUPT, status::EVENT_OVERFLOW] {
        let mut allowed = 10;
        let mut admits = || {
            allowed -= 1;
            allowed >= 0
        };
        assert!(!take_events(&Stuck(status), &mut admits, |_| ()));
    }
}

#[test]
fn features() {
    // As QEMU 10.2 reports them: PreF, PPR, GT, IA, GA, HE and HATS 10b,
    // and XT with xtsup=on.
    let plain = ExtFeatures(0x0000_0000_0000_29D3);
    assert!(plain.invalidate_all() && plain.guest_apic() && !plain.x2apic());
    assert_eq!(plain.levels(), Some(4));
    assert!(ExtFeatures(plain.0 | 4).x2apic());
    assert_eq!(ExtFeatures(3 << 10).levels(), None);
    assert_eq!(ExtFeatures(0).levels(), Some(4));
    assert!(!ExtFeatures(0).invalidate_all() && !ExtFeatures(0).guest_apic());
}

#[test]
fn unit_control_flags() {
    assert_eq!(control_flags(0), 1 << 10);
    for flags in 0..16u8 {
        let bit = |i: u8, control: u32| if flags & (1 << i) != 0 { 1u64 << control } else { 0 };
        let expected = 1 << 10 | bit(0, 1) | bit(1, 8) | bit(2, 9) | bit(3, 11);
        assert_eq!(control_flags(flags), expected, "{flags:#x}");
        // Bits 4 to 7 say nothing of the control register.
        for high in 1..16u8 {
            assert_eq!(control_flags(high << 4 | flags), expected, "{high:#x}{flags:x}");
        }
    }
}

#[test]
fn a_unit_turned_off_keeps_the_filter_of_the_firmware() {
    assert_eq!(control_off(0), 0);
    // SmiFEn and SmiFLogEn stay as they were, nothing else does.
    assert_eq!(control_off(1 << 22), 1 << 22);
    assert_eq!(control_off(1 << 24), 1 << 24);
    assert_eq!(control_off(!0), 1 << 22 | 1 << 24);
}

#[test]
fn device_table_entries() {
    let host = entry_pass_through(1);
    assert_eq!(host, [0x6000_0000_0000_0003, 1]);
    assert_eq!(translation(host), Translation::PassThrough);
    assert_eq!(domain(host), 1);
    let guest = entry_translated(0x1234_5000, 4, 7);
    assert_eq!(guest, [0x6000_0000_1234_5803, 7]);
    assert_eq!(translation(guest), Translation::Tables(0x1234_5000));
    assert_eq!(entry_translated(0x1000, 3, 2)[0], 0x6000_0000_0000_1603);
    // Revoked: valid, with no valid translation, neither read nor write.
    assert_eq!(entry_blocked(), [1, 0]);
    assert_eq!(translation(entry_blocked()), Translation::Blocked);
    // An entry that is not valid passes everything: never written.
    assert_eq!(translation([0, 0]), Translation::PassThrough);
}

#[test]
fn device_table_interrupts() {
    // IV, IntCtl 00b: every interrupt aborted.
    assert_eq!(INTERRUPTS_BLOCKED, 1);
    // IV, 2^8 entries, IntCtl 10b.
    assert_eq!(interrupts_remapped(0x8765_4000, IRT_LOG_ENTRIES), 0x2000_0000_8765_4011);
}

#[test]
fn base_registers() {
    assert_eq!(device_table_base(0x20_0000, 512), 0x20_01FF);
    assert_eq!(device_table_base(0x5000, 1), 0x5000);
    assert_eq!(ring_base(0x7000, RING_LOG_ENTRIES), 0x0800_0000_0000_7000);
}

#[test]
fn page_table_entries() {
    for (level, expected) in [(3, 0x6000_0000_0000_9601), (2, 0x6000_0000_0000_9401), (1, 0x6000_0000_0000_9201)] {
        let e = directory_entry(0x9000, level);
        assert_eq!(e, expected);
        assert_eq!(next_level(e), level);
    }
    // Present, coherent whatever the device asks for (bit 60), read, write.
    assert_eq!(page_entry(0xA000, true, false), 0x3000_0000_0000_A001);
    assert_eq!(page_entry(0xA000, false, true), 0x5000_0000_0000_A001);
    assert_eq!(page_entry(0xA000, true, true), 0x7000_0000_0000_A001);
    assert_eq!(page_entry(0xA000, false, false), 0);
    assert_eq!(next_level(page_entry(0xA000, true, true)), 0);
    let address = (5u64 << 39) | (6 << 30) | (7 << 21) | (8 << 12) | 0x123;
    assert_eq!([3, 2, 1, 0].map(|level| index(address, level)), [5, 6, 7, 8]);
}

#[test]
fn commands() {
    assert_eq!(completion_wait(0x0001_2345_6788, 9), [0x2345_678D, 0x1000_0001, 9, 0]);
    assert_eq!(invalidate_device_entry(0x00F8), [0x00F8, 0x2000_0000, 0, 0]);
    assert_eq!(invalidate_domain(0x1234), [0, 0x3000_1234, 0xFFFF_F003, 0x7FFF_FFFF]);
    assert_eq!(invalidate_interrupt_table(0xA0), [0xA0, 0x5000_0000, 0, 0]);
    assert_eq!(invalidate_all(), [0, 0x8000_0000, 0, 0]);
}

/// The bytes a command to invalidate pages names, as a unit decodes them
/// (and QEMU's does): `(base, size)`, `None` for the whole space.
fn invalidated([_, _, low, high]: Command) -> Option<(u64, u64)> {
    let word = u64::from(low) | u64::from(high) << 32;
    let address = word & !0xFFF;
    if word & u64::from(SIZE) == 0 {
        return Some((address, 4096));
    }
    let clear = (address | 0xFFF).trailing_ones();
    (clear < 51).then(|| (address & !((2 << clear) - 1), 2 << clear))
}

#[test]
fn page_invalidations() {
    // One page: no size bit, and no more than the page (its directory
    // entries go too).
    assert_eq!(invalidate_pages(7, 0x1234_5000, 0x1234_6000), [0, 0x3000_0007, 0x1234_5002, 0]);
    assert_eq!(invalidate_pages(7, 0x5010, 0x5020), [0, 0x3000_0007, 0x5002, 0]);
    assert_eq!(invalidate_pages(7, 0x3_0000_1000, 0x3_0000_2000), [0, 0x3000_0007, 0x1002, 3]);
    // 8 KiB, aligned: bit 12 is the lowest clear one.
    let pair = invalidate_pages(7, 0x2000, 0x4000);
    assert_eq!(pair, [0, 0x3000_0007, 0x2003, 0]);
    assert_eq!(invalidated(pair), Some((0x2000, 0x2000)));
    // 64 KiB, aligned: bit 15.
    let block = invalidate_pages(7, 0x1_0000, 0x2_0000);
    assert_eq!(block, [0, 0x3000_0007, 0x1_7003, 0]);
    assert_eq!(invalidated(block), Some((0x1_0000, 0x1_0000)));
    // Two pages across a boundary: the window that holds both.
    let across = invalidate_pages(7, 0x1_F000, 0x2_1000);
    assert_eq!(across, [0, 0x3000_0007, 0x1_F003, 0]);
    assert_eq!(invalidated(across), Some((0, 0x4_0000)));
    // Above 4 GiB.
    assert_eq!(invalidated(invalidate_pages(7, 0x4_0000_0000, 0x4_4000_0000)), Some((0x4_0000_0000, 0x4000_0000)));
    // The largest window that is not everything, and past it.
    assert_eq!(invalidated(invalidate_pages(7, 0, 1 << 51)), Some((0, 1 << 51)));
    assert_eq!(invalidate_pages(7, 0, 1 << 52), invalidate_domain(7));
    assert_eq!(invalidate_pages(7, (1 << 51) - 4096, (1 << 51) + 4096), invalidate_domain(7));
    assert_eq!(invalidate_pages(7, 0, u64::MAX), invalidate_domain(7));
    assert_eq!(invalidated(invalidate_domain(7)), None);
}

#[test]
fn page_invalidations_hold_their_range_and_no_more_than_needed() {
    let pages = [0u64, 1, 2, 3, 7, 8, 15, 16, 31, 32, 511, 512, 513, 0x3_FFFF, 0x4_0000, 0x10_0000, 0x3F_FFFF];
    for &a in &pages {
        for &b in pages.iter().filter(|&&b| b >= a) {
            let (start, end) = (a * 4096, (b + 1) * 4096);
            let (base, size) = invalidated(invalidate_pages(1, start, end)).unwrap();
            assert!(size.is_power_of_two() && base.is_multiple_of(size), "{start:#x}-{end:#x}");
            assert!(base <= start && end <= base + size, "{start:#x}-{end:#x}: {base:#x}, {size:#x}");
            // Half of it would not hold them.
            assert!(size == 4096 || start / (size / 2) != (end - 1) / (size / 2), "{start:#x}-{end:#x}");
        }
    }
}

#[test]
fn units_are_told_what_changed() {
    let mut changes = Changes::default();
    // Nothing did, as far as is known: if pages were taken away, all goes.
    assert_eq!(changes.command(7, false, true), None);
    assert_eq!(changes.command(7, true, false), Some(invalidate_domain(7)));
    // What holds all that did, and once.
    changes.add(0x5000, 0x6000);
    changes.add(0x2000, 0x3000);
    assert_eq!(changes.command(7, true, false), Some(invalidate_pages(7, 0x2000, 0x6000)));
    assert_eq!(changes.command(7, false, true), None);
    // Pages added matter to units that cache absent entries alone.
    changes.add(0x5000, 0x6000);
    assert_eq!(changes.command(7, false, false), None);
    changes.add(0x8000, 0x9000);
    assert_eq!(changes.command(7, false, true), Some(invalidate_pages(7, 0x8000, 0x9000)));
}

#[test]
fn what_a_unit_did_not_do_is_made_up_for() {
    for (unmapped, np_cache) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut changes = Changes::default();
        changes.add(0x5000, 0x6000);
        assert_eq!(changes.command(7, true, np_cache), Some(invalidate_pages(7, 0x5000, 0x6000)));
        changes.missed();
        // Whatever changes until the next command, and whatever that is
        // for, it names the whole domain: until every unit has done it.
        changes.add(0x9000, 0xA000);
        assert_eq!(changes.command(7, unmapped, np_cache), Some(invalidate_domain(7)));
        changes.missed();
        assert_eq!(changes.command(7, unmapped, np_cache), Some(invalidate_domain(7)));
        // From then on, it names what changed.
        changes.add(0x9000, 0xA000);
        assert_eq!(changes.command(7, true, np_cache), Some(invalidate_pages(7, 0x9000, 0xA000)));
    }
}

#[test]
fn interrupt_entries() {
    let irte = Irte { vector: 0x51, destination: 3, level: false };
    assert_eq!(irte.basic(), 0x0051_0301);
    assert_eq!(irte.wide(), [0x301, 0x51]);
    let level = Irte { level: true, ..irte };
    assert_eq!(level.basic(), 0x0051_0321);
    assert_eq!(level.wide(), [0x321, 0x51]);
    // Past 255, and past 2^24: bits 31:24 go to the top of the entry.
    let far = Irte { vector: 0x30, destination: 0x103, level: false };
    assert_eq!(far.wide(), [0x1_0301, 0x30]);
    let farther = Irte { destination: 0x0100_0005, ..far };
    assert_eq!(farther.wide(), [0x501, 0x0100_0000_0000_0030]);
}

#[test]
fn interrupt_format() {
    let choose = IrteFormat::choose;
    assert_eq!(choose(true, true, true, 0), Some(IrteFormat::X2Apic));
    assert_eq!(choose(true, true, true, 300), Some(IrteFormat::X2Apic));
    assert_eq!(choose(true, false, true, 0), Some(IrteFormat::Basic));
    assert_eq!(choose(false, true, true, 0xFF), Some(IrteFormat::Basic));
    assert_eq!(choose(true, true, false, 0), Some(IrteFormat::Basic));
    assert_eq!(choose(true, false, true, 0x100), None);
    assert_eq!(IrteFormat::X2Apic.control(), (1 << 17) | (1 << 50));
    assert_eq!((IrteFormat::Basic.control(), IrteFormat::Basic.bytes(), IrteFormat::X2Apic.bytes()), (0, 4, 16));
}

#[test]
fn messages() {
    assert_eq!(msi_message(0x51), (0xFEE0_0000, 0x51));
    assert_eq!(ioapic_entry(0x31, true, true, false), 0xA031);
    assert_eq!(ioapic_entry(0x31, false, false, true), 0x1_0031);
    assert_eq!(unit_message(2, 0xF5), (0xFEE0_2000, 0xF5));
    assert_eq!(xt_interrupt(0x0102_0304, 0xF5), 0x0100_00F5_0203_0400);
}

#[test]
fn capabilities_are_found() {
    // As QEMU's AMDVI-PCI has them: MSI (the real one), a HyperTransport
    // one, a second MSI and AMD-Vi's, from the head of the list.
    let config = |at: u8| -> u32 {
        match at {
            0x04 => 1 << 20,
            0x34 => 0x64,
            0x64 => 0x60 << 8 | 0x05,
            0x60 => 0x58 << 8 | 0x08,
            0x58 => 0x40 << 8 | 0x05,
            0x40 => 0x000F,
            _ => 0,
        }
    };
    assert_eq!(find_capability(config, CAPABILITY_MSI), Some(0x64));
    assert_eq!(find_capability(config, CAPABILITY_ID), Some(0x40));
    assert_eq!(find_capability(config, 0x10), None);
    // Without a list, or with one that loops.
    assert_eq!(find_capability(|_| 0, CAPABILITY_MSI), None);
    let looping = |at: u8| match at {
        0x04 => 1 << 20,
        0x34 => 0x40,
        _ => 0x40 << 8 | 0x01,
    };
    assert_eq!(find_capability(looping, CAPABILITY_MSI), None);
}

#[test]
fn events() {
    // A write of 02:00.0 in domain 3 refused: present, write.
    let e = Event::decode([0x0200, 0x2030_0003, 0x5000, 0x1]).unwrap();
    assert_eq!((e.code, e.source, e.domain, e.address), (IO_PAGE_FAULT, 0x0200, 3, 0x1_0000_5000));
    assert!(e.is_write() && !e.is_interrupt());
    assert_eq!(e.reason(), "the page does not allow it");
    let flags = |f: u16| Event { flags: f, ..e };
    assert_eq!(flags(0).reason(), "an I/O page fault");
    // Present, with a reserved bit set (bits 20 and 23 of the second word).
    let reserved = Event::decode([0x0200, 0x2090_0003, 0x5000, 0x1]).unwrap();
    assert_eq!(reserved.reason(), "a reserved bit set in a table");
    assert!(!flags(fault::TRANSLATION_REQUEST).is_write());
    // Flagged an interrupt: one only where interrupts are raised.
    assert!(!flags(fault::INTERRUPT).is_interrupt());
    assert!(Event { address: 0xFEE0_0000, ..flags(fault::INTERRUPT) }.is_interrupt());
    for code in 1..=9 {
        let e = Event::decode([0, (code as u32) << 28, 0, 0]).unwrap();
        assert_eq!(e.code, code);
        assert_ne!(e.reason(), "an unknown event");
    }
    assert_eq!(Event::decode([0; 4]), None);
}
