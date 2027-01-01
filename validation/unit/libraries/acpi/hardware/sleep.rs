// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of complete journeys into sleeping states and back, checked step by step.

use acpi::bytecode::assembly::{Package, Term};
use acpi::bytecode::token::Token::{Argument, Debug};
use acpi::foundation::error::Error;
use acpi::foundation::platform::Location;
use acpi::hardware::event::GeneralEvents;
use acpi::hardware::fixed::FixedHardware;
use acpi::hardware::sleep::{Indicator, SystemState, Transition, WakeReport};
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::table::system::fixed::FixedDescription;

use crate::hardware::fixed::{CONTROL, STATUS, chipset, description, reduced_description};
use crate::machine::host::{Gremlin, Simulator};
use crate::{Laboratory, codes, device, give, method, name, store};

fn methods() -> impl Term {
    (
        name("_S0", Package((0_u64, 0_u64, 0_u64, 0_u64))),
        name("_S1", Package((0x0201_u64,))),
        name("_S3", Package((5_u64, 6_u64, 0_u64, 0_u64))),
        name("_S4", Package(("bad",))),
        name("_S2", Package(())),
        name("_S5", 0x0403_u64),
        method(
            "_TTS",
            1,
            (store("transition", Debug), store(Argument(0), Debug)),
        ),
        method(
            "_PTS",
            1,
            (store("prepare", Debug), store(Argument(0), Debug)),
        ),
        method(
            "_WAK",
            1,
            (
                store("wake", Debug),
                store(Argument(0), Debug),
                give(Package((1_u64, 1_u64))),
            ),
        ),
        device(
            "\\_SI.MARK",
            method(
                "\\_SI._SST",
                1,
                (store("indicate", Debug), store(Argument(0), Debug)),
            ),
        ),
    )
}

fn react(host: &mut Simulator, location: Location, written: Option<u64>) {
    if location == (Location::Port { address: CONTROL }) && written.unwrap_or(0) >> 13 & 1 != 0 {
        *host.port(CONTROL) &= !(1 << 13);
        *host.port(STATUS) |= 0x8000;
    }
    if location == (Location::Memory { address: 0x500 }) && written.unwrap_or(0) >> 5 & 1 != 0 {
        host.store(0x501, &[0x80]);
    }
}

fn laboratory() -> Laboratory {
    Laboratory {
        host: Simulator {
            react: Some(react),
            is_recording: true,
            ..chipset()
        },
        ..Laboratory::new(methods())
    }
}

#[test]
fn a_suspended_machine_comes_back_in_order() {
    let mut laboratory = laboratory();
    let (mut machine, host) = laboratory.boot();
    let hardware = FixedHardware::new(&description());
    let events = [GeneralEvents::new(&description(), &machine).unwrap()];
    *host.port(CONTROL) = 1;
    host.journal.clear();
    let state = SystemState::Suspension;
    assert!(Transition::is_supported(&machine, state));
    Transition::announce(&mut machine, host, state).unwrap();
    let transition = Transition::prepare(&mut machine, host, state).unwrap();
    transition.enter(host, &hardware, &events).unwrap();
    let report = transition
        .leave(&mut machine, host, &hardware, &events)
        .unwrap();
    assert_eq!(
        report,
        WakeReport {
            lacked_power: true,
            was_too_hot: false,
            effective_state: Some(SystemState::Standby),
        }
    );
    let story: Vec<_> = host
        .journal
        .iter()
        .filter(|entry| {
            let is_control = entry.starts_with("write") && entry.contains("1028");
            is_control || entry.starts_with("debug") || entry.starts_with("flush")
        })
        .map(String::as_str)
        .collect();
    assert_eq!(
        story,
        [
            "debug \"transition\"",
            "debug 0x3",
            "debug \"prepare\"",
            "debug 0x3",
            "debug \"indicate\"",
            "debug 0x3",
            "write Port { address: 1028 } Word = 0x1401",
            "flush Everything",
            "write Port { address: 1028 } Word = 0x3401",
            "write Port { address: 1028 } Word = 0x1",
            "debug \"indicate\"",
            "debug 0x2",
            "debug \"wake\"",
            "debug 0x3",
            "debug \"indicate\"",
            "debug 0x1",
        ]
    );
    assert_eq!(*host.port(STATUS), 0);
    assert_eq!(*host.port(CONTROL), 1);
}

#[test]
fn events_wait_while_the_machine_sleeps() {
    let mut laboratory = laboratory();
    let (mut machine, host) = laboratory.boot();
    let hardware = FixedHardware::new(&description());
    let mut events = [GeneralEvents::new(&description(), &machine).unwrap()];
    events[0].enable(host, 2).unwrap();
    events[0].allow_waking(5);
    *host.port(STATUS) = 0x8000;
    let state = SystemState::Suspension;
    let transition = Transition::prepare(&mut machine, host, state).unwrap();
    host.journal.clear();
    transition.enter(host, &hardware, &events).unwrap();
    let first = "write Port { address: 1024 } Word = 0x8000";
    assert_eq!(host.journal[0], first);
    assert_eq!(*host.port(0x422), 1 << 5);
    transition
        .leave(&mut machine, host, &hardware, &events)
        .unwrap();
    assert_eq!(*host.port(0x422), 1 << 2);
}

#[test]
fn both_control_blocks_learn_their_kind() {
    let mut laboratory = laboratory();
    let (mut machine, host) = laboratory.boot();
    let hardware = FixedHardware::new(&FixedDescription {
        second_control_block: 0x414,
        ..description()
    });
    for (state, first, second) in [
        (SystemState::Suspension, 5, 6),
        (SystemState::Standby, 1, 2),
        (SystemState::SoftOff, 3, 4),
    ] {
        let transition = Transition::prepare(&mut machine, host, state).unwrap();
        transition.enter(host, &hardware, &[]).unwrap();
        assert_eq!(*host.port(CONTROL) >> 10 & 7, first);
        assert_eq!(*host.port(0x414) >> 10 & 7, second);
    }
}

#[test]
fn caches_are_flushed_only_to_keep_memory() {
    let mut laboratory = Laboratory {
        host: Simulator {
            react: Some(react),
            is_recording: true,
            ..chipset()
        },
        ..Laboratory::from_source(
            "Name (_S3, Package () {3, 3})
            Name (_S5, Package () {5, 5})",
        )
    };
    let (mut machine, host) = laboratory.boot();
    let hardware = FixedHardware::new(&description());
    for (state, count) in [(SystemState::Suspension, 1), (SystemState::SoftOff, 0)] {
        let transition = Transition::prepare(&mut machine, host, state).unwrap();
        host.journal.clear();
        transition.enter(host, &hardware, &[]).unwrap();
        let is_flush = |entry: &&String| entry.starts_with("flush");
        assert_eq!(host.journal.iter().filter(is_flush).count(), count);
    }
}

#[test]
fn reduced_machines_use_their_own_registers() {
    let mut laboratory = laboratory();
    let (mut machine, host) = laboratory.boot();
    let hardware = FixedHardware::new(&reduced_description());
    let state = SystemState::Standby;
    let transition = Transition::prepare(&mut machine, host, state).unwrap();
    transition.enter(host, &hardware, &[]).unwrap();
    assert_eq!(host.load(0x500, 1), [1 << 2 | 1 << 5]);
    transition
        .leave(&mut machine, host, &hardware, &[])
        .unwrap();
    assert_eq!(host.load(0x500, 1), [1 << 2 | 1 << 5]);
}

#[test]
fn unusable_states_are_refused_before_anything_happens() {
    let mut laboratory = laboratory();
    let (mut machine, host) = laboratory.boot();
    host.journal.clear();
    for (state, error) in [
        (SystemState::DeepStandby, Error::IndexOutOfBounds),
        (SystemState::Hibernation, Error::UnexpectedType),
        (SystemState::Unknown(0), Error::Unsupported),
        (SystemState::Unknown(6), Error::Unsupported),
        (SystemState::Unknown(255), Error::Unsupported),
    ] {
        let outcome = Transition::prepare(&mut machine, host, state);
        assert_eq!(outcome.unwrap_err(), error, "{state:?}");
    }
    assert_eq!(host.journal, Vec::<String>::new());
    let mut laboratory = Laboratory::new(());
    let (mut machine, host) = laboratory.boot();
    let state = SystemState::DeepStandby;
    assert!(!Transition::is_supported(&machine, state));
    let outcome = Transition::prepare(&mut machine, host, state);
    assert_eq!(outcome.unwrap_err(), Error::Unsupported);
}

#[test]
fn a_machine_that_does_not_sleep_is_reported() {
    let mut laboratory = laboratory();
    let (mut machine, host) = laboratory.boot();
    host.react = None;
    let hardware = FixedHardware::new(&description());
    let state = SystemState::Suspension;
    let transition = Transition::prepare(&mut machine, host, state).unwrap();
    let outcome = transition.enter(host, &hardware, &[]);
    assert_eq!(outcome, Err(Error::TimeExhausted));
}

#[test]
fn every_method_is_optional() {
    let mut laboratory = Laboratory {
        host: Simulator {
            react: Some(react),
            ..chipset()
        },
        ..Laboratory::new((name("_S3", Package((5_u64, 5_u64))), name("_WAK", 2_u64)))
    };
    let (mut machine, host) = laboratory.boot();
    let hardware = FixedHardware::new(&description());
    let state = SystemState::Suspension;
    Transition::announce(&mut machine, host, SystemState::Working).unwrap();
    let transition = Transition::prepare(&mut machine, host, state).unwrap();
    transition.enter(host, &hardware, &[]).unwrap();
    let report = transition
        .leave(&mut machine, host, &hardware, &[])
        .unwrap();
    assert_eq!(
        report,
        WakeReport {
            was_too_hot: true,
            ..WakeReport::default()
        }
    );
    assert_eq!(*host.port(CONTROL), 5 << 10);
    assert_eq!(Indicator::Off.show(&mut machine, host), Ok(()));
}

#[test]
fn a_failing_wake_method_does_not_stop_the_wake() {
    let mut laboratory = Laboratory {
        host: Simulator {
            react: Some(react),
            ..chipset()
        },
        ..Laboratory::new((
            name("_S1", Package((1_u64, 1_u64))),
            method("_WAK", 1, store(1_u64, "MISS")),
        ))
    };
    let (mut machine, host) = laboratory.boot();
    let hardware = FixedHardware::new(&description());
    let transition = Transition::prepare(&mut machine, host, SystemState::Standby).unwrap();
    transition.enter(host, &hardware, &[]).unwrap();
    let report = transition.leave(&mut machine, host, &hardware, &[]);
    assert_eq!(report, Ok(WakeReport::default()));
    assert_eq!(host.faults.len(), 1);
}

#[test]
fn every_state_has_its_indicator() {
    let mut laboratory = Laboratory {
        host: Simulator {
            react: Some(react),
            ..chipset()
        },
        ..Laboratory::from_source(
            "Name (_S0, Package () {0, 0})
            Name (_S1, Package () {1, 1})
            Name (_S4, Package () {4, 4})
            Name (_S5, Package () {5, 5})
            Name (SEEN, 0)
            Scope (\\_SI) {Method (_SST, 1) {SEEN = (SEEN << 4) | Arg0}}
            Method (_WAK, 1) {Return (\"awake\")}",
        )
    };
    let (mut machine, host) = laboratory.boot();
    let hardware = FixedHardware::new(&description());
    for (state, seen) in [
        (SystemState::Standby, 0x321),
        (SystemState::Hibernation, 0x421),
        (SystemState::SoftOff, 0x021),
        (SystemState::Working, 0x121),
    ] {
        let mark = machine.find(Node::ROOT, "SEEN").unwrap();
        machine.write(host, mark, &Object::Integer(0)).unwrap();
        let transition = Transition::prepare(&mut machine, host, state).unwrap();
        transition.enter(host, &hardware, &[]).unwrap();
        let report = transition.leave(&mut machine, host, &hardware, &[]);
        assert_eq!(report, Ok(WakeReport::default()), "{state:?}");
        assert_eq!(machine.object(mark), Ok(Object::Integer(seen)), "{state:?}");
    }
}

#[test]
fn machines_may_wake_without_a_word() {
    let mut laboratory = Laboratory {
        host: Simulator {
            react: Some(react),
            ..chipset()
        },
        ..Laboratory::from_source("Name (_S1, Package () {1, 1})")
    };
    let (mut machine, host) = laboratory.boot();
    let hardware = FixedHardware::new(&description());
    let transition = Transition::prepare(&mut machine, host, SystemState::Standby).unwrap();
    transition.enter(host, &hardware, &[]).unwrap();
    let report = transition.leave(&mut machine, host, &hardware, &[]);
    assert_eq!(report, Ok(WakeReport::default()));
    assert_eq!(host.faults.len(), 0);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        SystemState: u8 {
            Working = 0,
            Standby = 1,
            DeepStandby = 2,
            Suspension = 3,
            Hibernation = 4,
            SoftOff = 5,
        }
    }
}

#[test]
fn gremlins_cannot_hold_a_transition() {
    let mut laboratory = laboratory();
    let (mut machine, _) = laboratory.boot();
    for description in [description(), reduced_description()] {
        let hardware = FixedHardware::new(&description);
        Gremlin::torment(|gremlin| {
            let events = GeneralEvents::new(&description, &machine);
            let events: Vec<_> = events.into_iter().collect();
            for state in [SystemState::Standby, SystemState::Suspension] {
                let transition = Transition::prepare(&mut machine, gremlin, state).unwrap();
                transition.enter(gremlin, &hardware, &events).ok();
                transition
                    .leave(&mut machine, gremlin, &hardware, &events)
                    .ok();
            }
        });
    }
}
