// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `iommu::arm64::smmu`.

use core::cell::{Cell, RefCell};
use std::vec::Vec;

use super::command::{Command, forget_stream, forget_vmid, sync};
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
}

impl Errors for Smmu {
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
fn a_refused_command_is_left_to_whoever_gives_commands() {
    let smmu = Smmu::new(3);
    smmu.events();
    // The command queue's error, and the event queue's.
    smmu.errors.set((1 | 4, 0));
    let mut seen = 0;
    assert!(Events::new(3).take(&smmu, || true, |_| seen += 1));
    assert_eq!((seen, smmu.errors.get()), (3, (1 | 4, 4)));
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
    // It is told from the others by them, half-written ones among these.
    assert_eq!(ste_tables(&ste), Some(0x8000_1000));
    let half = [0, ste[1], ste[2], ste[3], 0, 0, 0, 0];
    for other in [ste_bypass(), ste_abort(), half] {
        assert_eq!(ste_tables(&other), None);
    }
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

/// A command that no SMMU knows.
const UNKNOWN: Command = [0xFF, 0];

/// An SMMU with a command queue of 8 entries, which gets on by one each time
/// it is looked at. It stops at a command that it refuses, notes the error,
/// and reads the entry again once that is acknowledged.
struct Commanded {
    entries: RefCell<[Command; 8]>,
    given: Cell<u32>,
    done: Cell<u32>,
    errors: Cell<(u32, u32)>,
    /// What it did, in order.
    did: RefCell<Vec<Command>>,
    /// How many looks it does nothing for, and whether it refuses anything.
    busy: Cell<u32>,
    refuses: Cell<bool>,
}

impl Commanded {
    fn new() -> Commanded {
        Commanded {
            entries: RefCell::default(),
            given: Cell::new(0),
            done: Cell::new(0),
            // One of the event queue's too, which is not for `Commands`.
            errors: Cell::new((4, 0)),
            did: RefCell::default(),
            busy: Cell::new(0),
            refuses: Cell::new(false),
        }
    }

    fn stopped(&self) -> bool {
        let (noted, acknowledged) = self.errors.get();
        (noted ^ acknowledged) & 1 != 0
    }

    /// How many commands wait before the entry of index `at` (with the wrap
    /// bit).
    fn before(&self, at: u32) -> u32 {
        at.wrapping_sub(self.done.get()) % 16
    }

    fn get_on(&self) {
        if let Some(left) = self.busy.get().checked_sub(1) {
            return self.busy.set(left);
        }
        if self.stopped() || self.before(self.given.get()) == 0 {
            return;
        }
        let command = self.entries.borrow()[self.done.get() as usize % 8];
        if self.refuses.get() || command == UNKNOWN {
            return self.errors.update(|(noted, acknowledged)| (noted ^ 1, acknowledged));
        }
        self.did.borrow_mut().push(command);
        self.done.update(|at| (at + 1) % 16);
    }

    /// What it did since it was last asked.
    fn did(&self) -> Vec<Command> {
        self.did.take()
    }
}

impl Errors for Commanded {
    fn errors(&self) -> (u32, u32) {
        self.get_on();
        self.errors.get()
    }

    fn acknowledge(&self, errors: u32) {
        let (noted, acknowledged) = self.errors.get();
        assert!(self.stopped() && acknowledged ^ errors == 1, "{errors} is acknowledged, not that it stopped");
        self.errors.set((noted, errors));
    }
}

impl Orders for Commanded {
    fn write(&self, index: u32, command: Command) {
        self.get_on();
        // It may be reading what waits, but for what it stopped at.
        let (at, waiting) = (self.before(index) % 8, self.before(self.given.get()));
        assert!(at >= waiting || at == 0 && self.stopped(), "entry {index} is written under its eyes");
        self.entries.borrow_mut()[index as usize] = command;
    }

    fn give(&self, given: u32) {
        self.get_on();
        assert!(self.before(given) <= 8, "the queue overflows");
        self.given.set(given);
    }

    fn done(&self) -> u32 {
        self.get_on();
        // With the reason of the last error, which is not part of the index.
        self.done.get() | 1 << 24
    }
}

/// Lets a call wait for `looks` more looks.
fn looks(mut looks: u32) -> impl FnMut() -> bool {
    move || {
        looks = looks.saturating_sub(1);
        looks > 0
    }
}

const REFUSED: Result<(), &str> = Err("the SMMU refused a command");
const STUCK: Result<(), &str> = Err("the SMMU does not go through its commands");

#[test]
fn commands_are_done_in_order_and_then_a_sync() {
    let (smmu, mut commands) = (Commanded::new(), Commands::new(3));
    for vmid in 0..40 {
        assert_eq!(commands.give(&smmu, &[forget_vmid(vmid), forget_stream(9)], looks(10)), Ok(()));
        assert_eq!(smmu.did(), [forget_vmid(vmid), forget_stream(9), sync()]);
    }
}

#[test]
fn an_smmu_goes_on_after_a_command_it_refuses() {
    let (smmu, mut commands) = (Commanded::new(), Commands::new(3));
    let known = forget_vmid(7);
    for round in 0..20 {
        // A sync is done in its place, and nothing that came after it.
        for (call, did) in [
            (&[UNKNOWN][..], &[sync()][..]),
            (&[UNKNOWN, known], &[sync()]),
            (&[known, UNKNOWN], &[known, sync()]),
            (&[known, UNKNOWN, known], &[known, sync()]),
        ] {
            assert_eq!(commands.give(&smmu, call, looks(10)), REFUSED, "round {round}: {call:?}");
            assert_eq!((smmu.did(), smmu.stopped()), (did.to_vec(), false), "round {round}: {call:?}");
        }
        assert_eq!(commands.give(&smmu, &[known], looks(10)), Ok(()), "round {round}");
        assert_eq!(smmu.did(), [known, sync()]);
    }
}

#[test]
fn an_smmu_that_refuses_even_a_sync_is_not_waited_for() {
    let (smmu, mut commands) = (Commanded::new(), Commands::new(3));
    for round in 0..20 {
        smmu.refuses.set(true);
        for _ in 0..20 {
            let mut waited = 0;
            let may_wait = || {
                waited += 1;
                waited < 100
            };
            assert_eq!(commands.give(&smmu, &[forget_vmid(7)], may_wait), STUCK, "round {round}");
            assert!(waited < 5, "round {round}: waited for {waited} looks");
        }
        // Once it takes them again, nothing is left of that.
        smmu.refuses.set(false);
        smmu.did();
        assert_eq!(commands.give(&smmu, &[forget_vmid(8)], looks(10)), Ok(()), "round {round}");
        assert_eq!(smmu.did(), [sync(), forget_vmid(8), sync()]);
    }
}

#[test]
fn what_an_smmu_is_late_with_is_not_taken_for_done() {
    let (smmu, mut commands) = (Commanded::new(), Commands::new(3));
    for round in 0..20 {
        // However often it is asked, the queue does not fill.
        smmu.busy.set(u32::MAX);
        for _ in 0..20 {
            assert_eq!(commands.give(&smmu, &[forget_vmid(7)], looks(10)), STUCK, "round {round}");
        }
        assert!(smmu.did().is_empty());
        smmu.busy.set(0);
        assert_eq!(commands.give(&smmu, &[forget_vmid(8)], looks(10)), Ok(()), "round {round}");
        assert_eq!(smmu.did(), [forget_vmid(7), forget_vmid(8), sync()]);
        // Nor does it matter to what comes after it that it is refused late.
        smmu.busy.set(50);
        assert_eq!(commands.give(&smmu, &[UNKNOWN], looks(10)), STUCK, "round {round}");
        assert_eq!(commands.give(&smmu, &[forget_vmid(9)], looks(50)), Ok(()), "round {round}");
        assert_eq!(smmu.did(), [sync(), forget_vmid(9), sync()]);
    }
}

/// Whatever an SMMU refuses, and however late it is, commands are said to be
/// done only if they are.
#[test]
fn what_is_said_to_be_done_is_done() {
    let mut state = 1u64;
    let mut below = |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) % n
    };
    let (smmu, mut commands, mut confirmed) = (Commanded::new(), Commands::new(3), 0);
    for number in 0..100_000 {
        let mut call: Vec<_> = (0..=below(3)).map(|other| forget_stream(number * 4 + other as u32)).collect();
        if below(5) == 0 {
            call[0] = UNKNOWN;
        }
        smmu.refuses.set(below(9) == 0);
        smmu.busy.set(if below(4) == 0 { below(30) as u32 } else { 0 });
        if commands.give(&smmu, &call, looks(1 + below(20) as u32)).is_ok() {
            confirmed += 1;
            call.push(sync());
            let did = smmu.did();
            assert!(did.ends_with(&call), "{call:?} is said to be done, and {did:?} is");
        }
    }
    assert!(confirmed > 50_000, "{confirmed}");
}
