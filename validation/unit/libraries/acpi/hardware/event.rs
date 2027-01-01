// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of general-purpose events from the first signal to the last acknowledgement.

use core::iter::once;

use acpi::bytecode::assembly::Term;
use acpi::foundation::address::AddressSpace;
use acpi::foundation::error::Error;
use acpi::foundation::platform::Location;
use acpi::hardware::event::{EventSet, GeneralEvents};
use acpi::machine::namespace::Node;
use acpi::machine::state::Machine;
use acpi::resource::interrupt::Trigger;
use acpi::table::system::fixed::{ExtendedBlocks, FixedDescription};

use crate::hardware::fixed::{address, chipset, description};
use crate::machine::host::{Gremlin, Simulator};
use crate::{Laboratory, device, exhaust, method, name, region, store};

const STATUS: u64 = 0x420;
const ENABLE: u64 = 0x422;
const SECOND_STATUS: u64 = 0x430;
const SECOND_ENABLE: u64 = 0x431;

fn event(text: &str, mark: u64) -> impl Term {
    method(text, 0, store(mark, "\\MARK"))
}

fn handlers() -> impl Term {
    (
        name("\\MARK", 0_u64),
        event("\\_GPE._L03", 3),
        event("\\_GPE._E0A", 0x0A),
        event("\\_GPE._E10", 0x10),
        event("\\_GPE._L21", 0x21),
        event("\\_GPE._L99", 0x99),
        region("\\_GPE.L__0", AddressSpace::SystemPort, 0, 1),
    )
}

fn mark(machine: &Machine<'_>) -> u64 {
    let mark = machine.find(Node::ROOT, "\\MARK").unwrap();
    machine.object(mark).unwrap().integer().unwrap()
}

fn laboratory() -> Laboratory {
    Laboratory {
        host: Simulator {
            is_recording: true,
            ..chipset()
        },
        ..Laboratory::new(handlers())
    }
}

#[test]
fn sets_hold_every_event() {
    let mut set = EventSet::EMPTY;
    assert!(set.is_empty());
    for event in 0..=u8::MAX {
        assert!(!set.contains(event));
        set.insert(event);
        assert!(set.contains(event));
    }
    assert_eq!(set.iter().count(), 256);
    for event in (0..=u8::MAX).step_by(3) {
        set.remove(event);
        assert!(!set.contains(event));
    }
    let expected: EventSet = (0..=u8::MAX).filter(|event| event % 3 != 0).collect();
    assert_eq!(set, expected);
    assert_eq!(expected.iter().next(), Some(1));
}

#[test]
fn handled_events_are_enabled_at_first() {
    let mut laboratory = laboratory();
    let (machine, host) = laboratory.boot();
    *host.port(STATUS) = 0xFF;
    let mut events = GeneralEvents::new(&description(), &machine).unwrap();
    events.allow_waking(0x21);
    events.initialize(&machine, host).unwrap();
    assert_eq!(*host.port(STATUS), 0);
    assert_eq!(*host.port(ENABLE), 1 << 3);
    assert_eq!(*host.port(ENABLE + 1), 1 << 2);
    assert_eq!(*host.port(SECOND_ENABLE), 0);
    assert_eq!(events.enabled(), [0x03, 0x0A].into_iter().collect());
    assert_eq!(events.waking(), once(0x21).collect());
    events.forbid_waking(0x21);
    assert!(events.waking().is_empty());
    assert!(events.pending().is_empty());
}

#[test]
fn handlers_know_their_trigger() {
    let mut laboratory = laboratory();
    let (machine, _) = laboratory.boot();
    let events = GeneralEvents::new(&description(), &machine).unwrap();
    let level = events.handler(&machine, 3).unwrap();
    assert_eq!(level.trigger, Trigger::Level);
    assert_eq!(machine.path(level.method).to_string(), "\\_GPE._L03");
    let edge = events.handler(&machine, 0x0A).unwrap();
    assert_eq!(edge.trigger, Trigger::Edge);
    assert_eq!(events.handler(&machine, 4), None);
}

#[test]
fn level_events_are_acknowledged_after_their_method() {
    let mut laboratory = laboratory();
    let (mut machine, host) = laboratory.boot();
    let mut events = GeneralEvents::new(&description(), &machine).unwrap();
    events.initialize(&machine, host).unwrap();
    *host.port(STATUS) = 0x18;
    host.journal.clear();
    events.service(&mut machine, host).unwrap();
    assert_eq!(mark(&machine), 3);
    assert_eq!(*host.port(STATUS), 0x10);
    assert_eq!(*host.port(ENABLE), 0x08);
    assert_eq!(
        host.journal,
        [
            "read Port { address: 1056 } Byte = 0x18",
            "write Port { address: 1058 } Byte = 0x0",
            "read Port { address: 1057 } Byte = 0x0",
            "read Port { address: 1072 } Byte = 0x0",
            "write Port { address: 1056 } Byte = 0x8",
            "write Port { address: 1058 } Byte = 0x8",
        ]
    );
}

#[test]
fn edge_events_are_acknowledged_before_their_method() {
    let mut laboratory = laboratory();
    let (mut machine, host) = laboratory.boot();
    let mut events = GeneralEvents::new(&description(), &machine).unwrap();
    events.initialize(&machine, host).unwrap();
    *host.port(STATUS + 1) = 4;
    host.journal.clear();
    events.service(&mut machine, host).unwrap();
    assert_eq!(
        host.journal[2..],
        [
            "write Port { address: 1059 } Byte = 0x0",
            "read Port { address: 1072 } Byte = 0x0",
            "write Port { address: 1057 } Byte = 0x4",
            "write Port { address: 1059 } Byte = 0x4",
        ]
    );
}

#[test]
fn unhandled_events_wait_for_a_driver() {
    let mut laboratory = laboratory();
    let (mut machine, host) = laboratory.boot();
    let mut events = GeneralEvents::new(&description(), &machine).unwrap();
    events.initialize(&machine, host).unwrap();
    events.enable(host, 0x26).unwrap();
    assert_eq!(*host.port(SECOND_ENABLE), 0x42);
    *host.port(SECOND_STATUS) = 0x42;
    events.service(&mut machine, host).unwrap();
    assert_eq!(events.pending(), once(0x26).collect());
    assert_eq!(*host.port(SECOND_STATUS), 0x40);
    assert_eq!(*host.port(SECOND_ENABLE), 0x02);
    assert!(events.take(host).unwrap().is_empty());
    events.acknowledge(host, 0x26).unwrap();
    events.finish(host, 0x26).unwrap();
    assert_eq!(*host.port(SECOND_STATUS), 0);
    assert_eq!(*host.port(SECOND_ENABLE), 0x42);
    events.disable(host, 0x26).unwrap();
    assert_eq!(*host.port(SECOND_ENABLE), 0x02);
    assert!(events.pending().is_empty());
}

#[test]
fn a_failing_method_does_not_block_the_others() {
    let mut laboratory = Laboratory {
        host: chipset(),
        ..Laboratory::new((handlers(), method("\\_GPE._L00", 0, store(1_u64, "MISS"))))
    };
    let (mut machine, host) = laboratory.boot();
    let mut events = GeneralEvents::new(&description(), &machine).unwrap();
    events.initialize(&machine, host).unwrap();
    *host.port(STATUS) = 0x09;
    events.service(&mut machine, host).unwrap();
    assert_eq!(host.faults.len(), 1);
    assert_eq!(mark(&machine), 3);
    assert_eq!(*host.port(ENABLE), 0x09);
    assert_eq!(*host.port(STATUS), 0);
}

#[test]
fn sleeping_leaves_waking_events_only() {
    let mut laboratory = laboratory();
    let (machine, host) = laboratory.boot();
    let mut events = GeneralEvents::new(&description(), &machine).unwrap();
    events.initialize(&machine, host).unwrap();
    events.allow_waking(0x0F);
    *host.port(STATUS) = 0xFF;
    events.arm(host).unwrap();
    assert_eq!(*host.port(STATUS), 0);
    assert_eq!(*host.port(ENABLE), 0);
    assert_eq!(*host.port(ENABLE + 1), 0x80);
    *host.port(STATUS + 1) = 0x81;
    let signaled = events.signaled(host).unwrap();
    assert_eq!(signaled, [0x08, 0x0F].into_iter().collect());
    events.restore(host).unwrap();
    assert_eq!(*host.port(ENABLE), 0x08);
    assert_eq!(*host.port(ENABLE + 1), 0x04);
    assert_eq!(*host.port(STATUS + 1), 0x81);
    host.journal.clear();
    events.arm(host).unwrap();
    let second_group = [
        "write Port { address: 1059 } Byte = 0x0",
        "write Port { address: 1057 } Byte = 0xFF",
        "write Port { address: 1059 } Byte = 0x80",
    ];
    assert_eq!(host.journal[3..6], second_group);
}

#[test]
fn a_new_beginning_forgets_everything() {
    let mut laboratory = laboratory();
    let (machine, host) = laboratory.boot();
    let mut events = GeneralEvents::new(&description(), &machine).unwrap();
    host.journal.clear();
    events.initialize(&machine, host).unwrap();
    let story = std::mem::take(&mut host.journal);
    let count = |start| {
        story
            .iter()
            .filter(|entry| entry.starts_with(start))
            .count()
    };
    assert_eq!(count("write Port { address: 1056 }"), 1);
    events.enable(host, 0x26).unwrap();
    *host.port(STATUS) = 0x08;
    assert_eq!(events.take(host), Ok(once(0x03).collect()));
    events.enter_idle(&machine, host).unwrap();
    host.journal.clear();
    events.initialize(&machine, host).unwrap();
    assert_eq!(host.journal, story);
    assert!(events.pending().is_empty());
    assert_eq!(events.enabled(), [0x03, 0x0A, 0x21].into_iter().collect());
}

#[test]
fn groups_may_begin_in_the_middle_of_a_byte() {
    let mut laboratory = laboratory();
    let (machine, host) = laboratory.boot();
    let shifted = FixedDescription {
        second_general_length: 4,
        second_general_base: 0x2C,
        ..description()
    };
    let mut events = GeneralEvents::new(&shifted, &machine).unwrap();
    for event in [0x2C, 0x33, 0x36] {
        events.enable(host, event).unwrap();
    }
    assert_eq!(*host.port(0x432), 0x81);
    assert_eq!(*host.port(0x433), 0x04);
    *host.port(0x430) = 0xFF;
    *host.port(0x431) = 0xFF;
    let expected: EventSet = [0x2C, 0x33, 0x36].into_iter().collect();
    assert_eq!(events.take(host), Ok(expected));
    assert_eq!(events.pending(), expected);
}

#[test]
fn groups_without_enabled_events_are_left_alone() {
    let mut laboratory = laboratory();
    let (machine, host) = laboratory.boot();
    let mut events = GeneralEvents::new(&description(), &machine).unwrap();
    events.enable(host, 0).unwrap();
    events.enable(host, 0x20).unwrap();
    host.journal.clear();
    assert!(events.take(host).unwrap().is_empty());
    let reads = [
        "read Port { address: 1056 } Byte = 0x0",
        "read Port { address: 1072 } Byte = 0x0",
    ];
    assert_eq!(host.journal, reads);
}

#[test]
fn events_that_cannot_run_are_reported_after_the_others() {
    let mut laboratory = laboratory();
    let (mut machine, host) = laboratory.boot();
    let mut events = GeneralEvents::new(&description(), &machine).unwrap();
    events.initialize(&machine, host).unwrap();
    exhaust(&mut machine);
    *host.port(STATUS) = 0x08;
    *host.port(STATUS + 1) = 0x04;
    let outcome = events.service(&mut machine, host);
    assert_eq!(outcome, Err(Error::MemoryExhausted));
    assert_eq!([*host.port(STATUS), *host.port(STATUS + 1)], [0; 2]);
    assert_eq!([*host.port(ENABLE), *host.port(ENABLE + 1)], [0x08, 0x04]);
    assert!(events.pending().is_empty());
}

#[test]
fn idling_keeps_waking_and_marked_events() {
    let mut laboratory = Laboratory {
        host: chipset(),
        ..Laboratory::new((
            handlers(),
            name("\\_GPE._I0A", 1_u8),
            name("\\_GPE._I05", 1_u8),
        ))
    };
    let (mut machine, host) = laboratory.boot();
    let mut events = GeneralEvents::new(&description(), &machine).unwrap();
    events.initialize(&machine, host).unwrap();
    events.allow_waking(0x06);
    *host.port(STATUS) = 0x48;
    events.enter_idle(&machine, host).unwrap();
    assert_eq!(*host.port(STATUS), 0x48);
    assert_eq!(*host.port(ENABLE), 0x40);
    assert_eq!(*host.port(ENABLE + 1), 0x04);
    assert_eq!(*host.port(SECOND_ENABLE), 0);
    *host.port(STATUS) = 0x48;
    *host.port(STATUS + 1) = 0x04;
    events.service(&mut machine, host).unwrap();
    assert_eq!(mark(&machine), 0x0A);
    assert_eq!(events.pending(), once(0x06).collect());
    assert_eq!(*host.port(ENABLE), 0);
    events.acknowledge(host, 0x06).unwrap();
    events.finish(host, 0x06).unwrap();
    assert_eq!(*host.port(ENABLE), 0x40);
    events.leave_idle(host).unwrap();
    assert_eq!(*host.port(STATUS), 0x08);
    assert_eq!(*host.port(ENABLE), 0x08);
    assert_eq!(*host.port(ENABLE + 1), 0x04);
    assert_eq!(*host.port(SECOND_ENABLE), 0x02);
    events.service(&mut machine, host).unwrap();
    assert_eq!(mark(&machine), 3);
}

#[test]
fn devices_can_hold_blocks_of_their_own() {
    let code = (
        name("MARK", 0_u64),
        device("BLK0", method("_E07", 0, store(7_u64, "MARK"))),
    );
    let mut laboratory = Laboratory {
        host: chipset(),
        ..Laboratory::new(code)
    };
    let (mut machine, host) = laboratory.boot();
    let device = machine.find(Node::ROOT, "BLK0").unwrap();
    let location = Location::Memory { address: 0x8000 };
    let last = Location::Memory { address: u64::MAX };
    for (location, length) in [(location, 1), (last, 2)] {
        let outcome = GeneralEvents::of_device(device, location, length);
        let error = Error::InvalidStructure { position: 0 };
        assert_eq!(outcome.err(), Some(error));
    }
    let mut events = GeneralEvents::of_device(device, location, 2).unwrap();
    events.initialize(&machine, host).unwrap();
    assert_eq!(host.load(0x8000, 2), [0xFF, 0x80]);
    events.service(&mut machine, host).unwrap();
    assert_eq!(mark(&machine), 7);
}

#[test]
fn events_beyond_the_registers_are_refused() {
    let mut laboratory = laboratory();
    let (machine, host) = laboratory.boot();
    let mut events = GeneralEvents::new(&description(), &machine).unwrap();
    for event in [0x10, 0x1F, 0x28, 0xFF] {
        assert_eq!(events.enable(host, event), Err(Error::IndexOutOfBounds));
        assert_eq!(
            events.acknowledge(host, event),
            Err(Error::IndexOutOfBounds)
        );
    }
}

#[test]
fn machines_without_registers_have_no_events() {
    let mut laboratory = laboratory();
    let (machine, host) = laboratory.boot();
    let mut reduced = description();
    reduced.features.is_hardware_reduced = true;
    host.journal.clear();
    for description in [FixedDescription::default(), reduced] {
        let mut events = GeneralEvents::new(&description, &machine).unwrap();
        events.initialize(&machine, host).unwrap();
        assert!(events.enabled().is_empty());
        assert!(events.take(host).unwrap().is_empty());
        assert_eq!(events.enable(host, 3), Err(Error::IndexOutOfBounds));
    }
    assert_eq!(host.journal, Vec::<String>::new());
}

#[test]
fn the_highest_events_do_not_wrap() {
    let mut laboratory = laboratory();
    let (machine, host) = laboratory.boot();
    let tall = FixedDescription {
        second_general_length: 255,
        second_general_base: 251,
        ..description()
    };
    let mut events = GeneralEvents::new(&tall, &machine).unwrap();
    events.initialize(&machine, host).unwrap();
    events.enable(host, 255).unwrap();
    assert_eq!(*host.port(0x430 + 127), 1 << 4);
    *host.port(0x430) = 0xFF;
    assert_eq!(events.take(host), Ok(once(255).collect()));
}

#[test]
fn extended_blocks_take_precedence() {
    let mut laboratory = laboratory();
    let (machine, host) = laboratory.boot();
    let description = FixedDescription {
        extended: Some(ExtendedBlocks {
            first_general: address(AddressSpace::SystemMemory, 32, 0x9000),
            second_general: address(AddressSpace::SystemMemory, 16, 0x9100),
            ..ExtendedBlocks::default()
        }),
        ..description()
    };
    let mut events = GeneralEvents::new(&description, &machine).unwrap();
    events.initialize(&machine, host).unwrap();
    assert_eq!(host.load(0x9000, 4), [0xFF, 0xFF, 0x08, 0x04]);
    assert_eq!(host.load(0x9100, 2), [0xFF, 0x02]);
    assert_eq!(*host.port(ENABLE), 0);
}

#[test]
fn gremlins_cannot_hold_the_events() {
    let mut laboratory = laboratory();
    let (mut machine, _) = laboratory.boot();
    Gremlin::torment(|gremlin| {
        let mut events = GeneralEvents::new(&description(), &machine).unwrap();
        events.initialize(&machine, gremlin).ok();
        events.enable(gremlin, 3).ok();
        events.allow_waking(0x21);
        events.arm(gremlin).ok();
        events.restore(gremlin).ok();
        events.enter_idle(&machine, gremlin).ok();
        events.leave_idle(gremlin).ok();
        events.take(gremlin).ok();
        events.finish(gremlin, 3).ok();
        events.service(&mut machine, gremlin).ok();
        events.disable(gremlin, 3).ok();
    });
}
