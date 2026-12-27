// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `driver_virtual_machine::ledger`.

use super::*;

const MIB: u64 = 1 << 20;
/// The guest's RAM, which the monitor makes before the ledger.
const RAM: u64 = 512 * MIB;

/// What the monitor made, of which `memory` bytes for the guest.
fn made(memory: u64) -> MadeInfo {
    MadeInfo { memory: RAM + memory, ..MadeInfo::default() }
}

fn ledger() -> Ledger {
    Ledger::new(64 * MIB, 8 * MIB, 2, made(0))
}

#[test]
fn what_the_guest_made_counts_and_its_ram_does_not() {
    let l = ledger();
    assert_eq!(l.counted(made(0)), 0);
    assert_eq!(l.counted(made(48 * MIB)), 48 * MIB);
    assert!(l.fits(made(48 * MIB), 16 * MIB));
    assert!(!l.fits(made(48 * MIB), 16 * MIB + 1));
    assert!(!l.fits(made(0), u64::MAX));
    // Others' memory in its unread messages is kept for it too.
    let carried = MadeInfo { carried: 10 * MIB, ..made(48 * MIB) };
    assert!(l.fits(carried, 6 * MIB));
    assert!(!l.fits(carried, 6 * MIB + 1));
}

#[test]
fn messages_have_a_budget_of_their_own() {
    let l = ledger();
    let unread = |messages, memory| MadeInfo { messages, ..made(memory) };
    // Whatever memory the guest has, it may write.
    assert!(l.may_write(unread(0, 64 * MIB), 8 * MIB));
    assert!(l.may_write(unread(5 * MIB, 0), 3 * MIB));
    assert!(!l.may_write(unread(5 * MIB, 0), 3 * MIB + 1));
    assert!(!l.may_write(unread(9 * MIB, 0), 0));
    // And whatever it wrote, it may have memory.
    assert!(l.fits(unread(9 * MIB, 0), 64 * MIB));
}

#[test]
fn what_others_made_counts_once_while_the_guest_has_it() {
    let mut l = ledger();
    let none = made(0);
    l.received(none, 1, 16 * MIB).unwrap();
    assert_eq!(l.counted(none), 16 * MIB);
    // A second message with it, a duplicate, and a mapping.
    l.received(none, 1, 16 * MIB).unwrap();
    l.used(1);
    l.mapped(1).unwrap();
    assert_eq!(l.counted(none), 16 * MIB);
    // Its handles closed, the mapping keeps it.
    for _ in 0..3 {
        l.let_go(1);
        assert_eq!(l.counted(none), 16 * MIB);
    }
    l.unmapped(1);
    assert_eq!(l.counted(none), 0);
    assert!(l.received.is_empty());
}

#[test]
fn nothing_is_received_beyond_the_budget() {
    let mut l = ledger();
    let own = made(40 * MIB);
    assert_eq!(l.received(own, 1, 32 * MIB), Err(Error::LimitReached));
    assert_eq!(l.counted(own), 40 * MIB);
    // Refused, it is not the ledger's: closing it takes nothing off.
    l.let_go(1);
    l.received(own, 2, 24 * MIB).unwrap();
    assert_eq!(l.counted(own), 64 * MIB);
    // What it has already, it may have again.
    l.received(own, 2, 24 * MIB).unwrap();
    assert_eq!(l.received(own, 3, 1), Err(Error::LimitReached));
    // It let go of something of its own.
    l.received(made(0), 3, 1).unwrap();
}

#[test]
fn mappings_are_counted_whatever_they_map() {
    let mut l = ledger();
    // One of the guest's own VMOs, which the kernel counts.
    l.mapped(0).unwrap();
    l.received(made(0), 1, MIB).unwrap();
    l.mapped(1).unwrap();
    assert_eq!(l.mapped(1), Err(Error::LimitReached));
    l.let_go(1);
    assert_eq!(l.counted(made(0)), MIB, "a mapping refused is none");
    l.unmapped(0);
    l.mapped(1).unwrap();
    l.unmapped(1);
    l.unmapped(1);
    assert_eq!(l.counted(made(0)), 0);
}
