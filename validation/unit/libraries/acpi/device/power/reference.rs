// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of power transitions: order, sharing, failures, waking, enumeration and resuming.

use acpi::Error;
use acpi::device::Device;
use acpi::device::power::reference::{PowerReference, PowerReferences};
use acpi::device::power::state::PowerState::{self, ColdOff, FullyOn, HotOff, LightSleep};
use acpi::hardware::sleep::SystemState;
use acpi::machine::namespace::Node;
use acpi::machine::state::{Limits, Machine};

use crate::machine::host::Simulator;
use crate::{Laboratory, describe, locate};

const FIRMWARE: &str = r#"
    Name (LOG, "")
    Name (LUCK, 1)
    Method (NOTE, 1) { Concatenate (LOG, Arg0, LOG) }
    PowerResource (MAIN, 0, 1) {
        Name (LIVE, 0)
        Method (_STA) { Return (LIVE) }
        Method (_ON) { LIVE = 1 NOTE ("M+") Return (1 / LUCK) }
        Method (_OFF) { LIVE = 0 NOTE ("M-") Return (1 / LUCK) }
    }
    PowerResource (CORE, 0, 2) {
        Name (LIVE, 1)
        Method (_STA) { Return (LIVE) }
        Method (_ON) { LIVE = 1 NOTE ("C+") }
        Method (_OFF) { LIVE = 0 NOTE ("C-") }
    }
    PowerResource (FAIL, 0, 3) {
        Name (LIVE, 1)
        Method (_STA) { Return (LIVE) }
        Method (_ON) { NOTE ("F+") Return (1 / 0) }
        Method (_OFF) { NOTE ("F-") Return (1 / 0) }
    }
    Device (DEV0) {
        Name (_PR0, Package () { CORE, MAIN, CORE })
        Name (_PR3, Package () { MAIN })
        Method (_PS0) { NOTE ("0") }
        Method (_PS1) { NOTE ("1") }
        Method (_PS3) { NOTE ("3") }
    }
    Device (DEV1) {
        Name (_PR0, Package () { CORE })
        Name (_PRE, Package () { CORE, MAIN })
        Name (_PRW, Package () { 1, 3, MAIN })
        Method (_PSE, 1) { NOTE (Concatenate ("E", Arg0)) }
        Method (_PSW, 1) { NOTE (Concatenate ("P", Arg0)) }
    }
    Device (DEV2) {
        Name (_PR0, Package () { FAIL, CORE, MAIN })
        Name (_PRW, Package () { 2, 4 })
        Method (_DSW, 3) { NOTE ("D") NOTE (ToDecimalString (Arg0 * 100 + Arg1 * 10 + Arg2)) }
        Method (_PSW, 1) { NOTE ("never") }
    }
    Device (DEV3) {
        Name (_PR0, Package () { MAIN, "CORE" })
        Name (_PR1, Package () { MAIN, DEV0 })
        Name (_PR2, Package () { GONE, MAIN })
    }
    Device (DEV4) {
        Name (_PR0, Package () { FAIL })
        Name (_PR3, Package () { MAIN })
    }
"#;

type Script<'script> =
    &'script mut dyn FnMut(&mut Machine<'_>, &mut Simulator, &mut PowerReferences<'_>);

fn record(capacity: usize, script: Script<'_>) -> String {
    let mut laboratory = Laboratory::from_source(FIRMWARE);
    let (mut machine, host) = laboratory.boot();
    let mut memory = vec![PowerReference::VACANT; capacity];
    let mut references = PowerReferences::new(&mut memory);
    script(&mut machine, host, &mut references);
    let log = locate(&machine, "LOG");
    describe(machine.object(log))
}

fn change(
    machine: &mut Machine<'_>,
    host: &mut Simulator,
    references: &mut PowerReferences<'_>,
    device: &str,
    states: (Option<PowerState>, PowerState),
) -> acpi::Result<()> {
    let device = Device::new(locate(machine, device));
    let (previous, next) = states;
    device.change_power_state(machine, host, references, previous, next)
}

fn run_out_of_luck(machine: &mut Machine<'_>, host: &mut Simulator) {
    let luck = locate(machine, "LUCK");
    assert_eq!(machine.write(host, luck, &0_u64.into()), Ok(()));
}

fn counts(machine: &Machine<'_>, references: &PowerReferences<'_>) -> [usize; 3] {
    ["MAIN", "CORE", "FAIL"].map(|name| references.count(locate(machine, name)))
}

#[test]
fn resources_are_switched_in_their_own_order() {
    let log = record(2, &mut |machine, host, references| {
        let steps = [
            ((None, FullyOn), [1, 1, 0]),
            ((Some(FullyOn), HotOff), [1, 0, 0]),
            ((Some(HotOff), ColdOff), [0, 0, 0]),
            ((Some(ColdOff), FullyOn), [1, 1, 0]),
            ((Some(FullyOn), ColdOff), [0, 0, 0]),
        ];
        for (states, expected) in steps {
            let outcome = change(machine, host, references, "DEV0", states);
            assert_eq!(outcome, Ok(()), "{states:?}");
            assert_eq!(counts(machine, references), expected, "{states:?}");
        }
    });
    assert_eq!(log, "\"M+C+03C-M-M+C+03C-M-\"");
}

#[test]
fn shared_resources_stay_on() {
    let log = record(4, &mut |machine, host, references| {
        let steps = [
            ("DEV0", (None, FullyOn), [1, 1, 0]),
            ("DEV1", (None, FullyOn), [1, 2, 0]),
            ("DEV0", (Some(FullyOn), ColdOff), [0, 1, 0]),
            ("DEV0", (Some(ColdOff), FullyOn), [1, 2, 0]),
            ("DEV1", (Some(FullyOn), ColdOff), [1, 1, 0]),
        ];
        for (device, states, expected) in steps {
            let outcome = change(machine, host, references, device, states);
            assert_eq!(outcome, Ok(()), "{device} {states:?}");
            assert_eq!(counts(machine, references), expected, "{device} {states:?}");
        }
    });
    assert_eq!(log, "\"M+C+03M-M+0\"");
}

#[test]
fn states_deepen_or_start_again() {
    let log = record(4, &mut |machine, host, references| {
        let mut transition = |states| change(machine, host, references, "DEV0", states);
        let shallower = transition((Some(HotOff), LightSleep));
        assert_eq!(shallower, Err(Error::ValueOutOfRange));
        let unknown = transition((None, PowerState::Unknown(9)));
        assert_eq!(unknown, Err(Error::ValueOutOfRange));
        let unknown = transition((Some(PowerState::Unknown(9)), FullyOn));
        assert_eq!(unknown, Err(Error::ValueOutOfRange));
        assert_eq!(transition((Some(FullyOn), FullyOn)), Ok(()));
        assert_eq!(transition((Some(FullyOn), LightSleep)), Ok(()));
    });
    assert_eq!(log, "\"M+C+1C-M-\"");
}

#[test]
fn failures_leave_everything_as_it_was() {
    let log = record(4, &mut |machine, host, references| {
        let failure = change(machine, host, references, "DEV2", (None, FullyOn));
        assert_eq!(failure, Err(Error::DivisionByZero));
        assert_eq!(counts(machine, references), [0, 0, 0]);
        let shared = change(machine, host, references, "DEV1", (None, FullyOn));
        assert_eq!(shared, Ok(()));
        let failure = change(machine, host, references, "DEV2", (None, FullyOn));
        assert_eq!(failure, Err(Error::DivisionByZero));
        assert_eq!(counts(machine, references), [0, 1, 0]);
    });
    assert_eq!(log, "\"M+C+F+F-C-M-C+M+F+F-M-\"");
    let log = record(4, &mut |machine, host, references| {
        let asleep = change(machine, host, references, "DEV4", (None, HotOff));
        assert_eq!(asleep, Ok(()));
        let failure = change(machine, host, references, "DEV4", (Some(HotOff), FullyOn));
        assert_eq!(failure, Err(Error::DivisionByZero));
        assert_eq!(counts(machine, references), [1, 0, 0]);
    });
    assert_eq!(log, "\"M+F+F-\"");
}

#[test]
fn failures_to_turn_off_are_reported() {
    let log = record(4, &mut |machine, host, references| {
        let working = change(machine, host, references, "DEV0", (None, FullyOn));
        assert_eq!(working, Ok(()));
        run_out_of_luck(machine, host);
        let failure = change(machine, host, references, "DEV0", (Some(FullyOn), ColdOff));
        assert_eq!(failure, Err(Error::DivisionByZero));
        assert_eq!(counts(machine, references), [0, 0, 0]);
    });
    assert_eq!(log, "\"M+C+03C-M-\"");
}

#[test]
fn enumeration_needs_power_of_its_own() {
    let log = record(4, &mut |machine, host, references| {
        let device = Device::new(locate(machine, "DEV1"));
        let enabled = device.enable_enumeration(machine, host, references);
        assert_eq!(enabled, Ok(()));
        let working = change(machine, host, references, "DEV1", (None, FullyOn));
        assert_eq!(working, Ok(()));
        assert_eq!(counts(machine, references), [1, 2, 0]);
        let disabled = device.disable_enumeration(machine, host, references);
        assert_eq!(disabled, Ok(()));
        assert_eq!(counts(machine, references), [0, 1, 0]);
    });
    assert_eq!(log, "\"M+C+E0000000000000001E0000000000000000M-\"");
}

#[test]
fn devices_are_armed_with_power() {
    let log = record(4, &mut |machine, host, references| {
        let suspension = SystemState::Suspension;
        let plain = Device::new(locate(machine, "DEV1"));
        assert!(plain.can_wake(machine));
        let enabled = plain.enable_wake(machine, host, references, suspension, HotOff);
        assert_eq!(enabled, Ok(()));
        assert_eq!(counts(machine, references), [1, 0, 0]);
        let hibernation = SystemState::Hibernation;
        let deeper = plain.enable_wake(machine, host, references, hibernation, HotOff);
        assert_eq!(deeper, Err(Error::Unsupported));
        let disabled = plain.disable_wake(machine, host, references);
        assert_eq!(disabled, Ok(()));
        let capable = Device::new(locate(machine, "DEV2"));
        let enabled = capable.enable_wake(machine, host, references, hibernation, HotOff);
        assert_eq!(enabled, Ok(()));
        let disabled = capable.disable_wake(machine, host, references);
        assert_eq!(disabled, Ok(()));
        let helpless = Device::new(locate(machine, "DEV0"));
        assert!(!helpless.can_wake(machine));
        let enabled = helpless.enable_wake(machine, host, references, suspension, HotOff);
        assert_eq!(enabled, Err(Error::Unsupported));
        assert_eq!(counts(machine, references), [0, 0, 0]);
    });
    assert_eq!(log, "\"M+P0000000000000001P0000000000000000M-D143D0\"");
}

#[test]
fn resources_are_restored_after_sleep() {
    let log = record(4, &mut |machine, host, references| {
        for device in ["DEV0", "DEV1"] {
            let outcome = change(machine, host, references, device, (None, FullyOn));
            assert_eq!(outcome, Ok(()));
        }
        assert_eq!(references.restore(machine, host), Ok(()));
        for resource in ["MAIN.LIVE", "CORE.LIVE"] {
            let node = locate(machine, resource);
            assert_eq!(machine.write(host, node, &0_u64.into()), Ok(()));
        }
        assert_eq!(references.restore(machine, host), Ok(()));
        assert_eq!(counts(machine, references), [1, 2, 0]);
        let main = locate(machine, "MAIN.LIVE");
        assert_eq!(machine.write(host, main, &0_u64.into()), Ok(()));
        run_out_of_luck(machine, host);
        let failure = references.restore(machine, host);
        assert_eq!(failure, Err(Error::DivisionByZero));
        assert_eq!(counts(machine, references), [1, 2, 0]);
    });
    assert_eq!(log, "\"M+C+0M+C+M+\"");
}

#[test]
fn unused_resources_are_turned_off() {
    let log = record(4, &mut |machine, host, references| {
        let failure = references.turn_off_unused(machine, host);
        assert_eq!(failure, Err(Error::DivisionByZero));
        let fail = locate(machine, "FAIL.LIVE");
        assert_eq!(machine.write(host, fail, &0_u64.into()), Ok(()));
        assert_eq!(references.turn_off_unused(machine, host), Ok(()));
        let working = change(machine, host, references, "DEV0", (None, FullyOn));
        assert_eq!(working, Ok(()));
        assert_eq!(references.turn_off_unused(machine, host), Ok(()));
        let nodes = machine.descendants(Node::ROOT).count() as u64;
        for (operations, expected) in [
            (4 * nodes - 1, Err(Error::OperationsExhausted)),
            (4 * nodes, Ok(())),
        ] {
            machine.set_limits(Limits {
                operations,
                ..Limits::default()
            });
            assert_eq!(references.turn_off_unused(machine, host), expected);
        }
    });
    assert_eq!(log, "\"F-C-M+C+0\"");
}

#[test]
fn unusual_lists_are_refused_without_a_trace() {
    let log = record(1, &mut |machine, host, references| {
        let mut transition = |device, state| change(machine, host, references, device, state);
        let text = transition("DEV3", (None, FullyOn));
        assert_eq!(text, Err(Error::UnexpectedType));
        let device = transition("DEV3", (None, LightSleep));
        assert_eq!(device, Err(Error::InsufficientSpace));
        let space = transition("DEV0", (None, FullyOn));
        assert_eq!(space, Err(Error::InsufficientSpace));
        assert_eq!(transition("DEV1", (None, FullyOn)), Ok(()));
        assert_eq!(counts(machine, references), [0, 1, 0]);
    });
    assert_eq!(log, "\"C+\"");
    let log = record(2, &mut |machine, host, references| {
        let mut transition = |device, state| change(machine, host, references, device, state);
        let device = transition("DEV3", (None, LightSleep));
        assert_eq!(device, Err(Error::UnexpectedType));
        let missing = transition("DEV3", (None, PowerState::DeepSleep));
        assert_eq!(missing, Err(Error::UninitializedValue));
        assert_eq!(counts(machine, references), [0, 0, 0]);
    });
    assert_eq!(log, "\"\"");
}
