// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the embedded controller against a simulated chip that answers at its own pace.

use acpi::bytecode::assembly::Term;
use acpi::bytecode::operation::Operation;
use acpi::foundation::address::AddressSpace;
use acpi::foundation::error::Error;
use acpi::foundation::platform::Location;
use acpi::foundation::text::Text;
use acpi::hardware::controller::{ControllerStatus, EmbeddedController};
use acpi::machine::namespace::Node;
use acpi::machine::object::Object;
use acpi::table::device::embedded::EmbeddedControllerBoot;

use crate::hardware::fixed::address;
use crate::machine::host::{Gremlin, Simulator};
use crate::{Laboratory, device, exhaust, method, name, positions, store};

pub(crate) const MEMORY: u64 = 0xEC00;
const COMMAND: u64 = 0x66;
const DATA: u64 = 0x62;
const LAZINESS: u64 = 3;

fn cell<'host>(host: &'host mut Simulator, name: &str) -> &'host mut u64 {
    host.registers.entry(name.to_owned()).or_default()
}

fn answer(host: &mut Simulator, value: u64) {
    *cell(host, "output") = value;
    *cell(host, "full") = LAZINESS;
}

fn begin(host: &mut Simulator, command: u64) {
    *cell(host, "phase") = 0;
    *cell(host, "command") = command;
    match command {
        0x82 => {
            *cell(host, "burst") = 1;
            answer(host, 0x90);
        }
        0x83 => *cell(host, "burst") = 0,
        0x84 => {
            let query = std::mem::take(cell(host, "query"));
            answer(host, query & 0xFF);
            *cell(host, "query") = query >> 8;
        }
        _ => {}
    }
}

fn advance(host: &mut Simulator, value: u64) {
    let (command, phase) = (*cell(host, "command"), *cell(host, "phase"));
    let target = *cell(host, "address");
    match (command, phase) {
        (0x80, 0) => {
            let byte = host.load(MEMORY + value, 1)[0];
            answer(host, byte.into());
        }
        (0x81, 0) => *cell(host, "address") = value,
        (0x81, 1) => host.store(MEMORY + target, &[value.to_le_bytes()[0]]),
        _ => panic!("data {value:#X} without a command"),
    }
    *cell(host, "phase") += 1;
}

fn report(host: &mut Simulator) {
    let busy = cell(host, "busy");
    let is_busy = *busy != 0;
    *busy = busy.saturating_sub(1);
    let full = *cell(host, "full");
    if full > 1 {
        *cell(host, "full") = full - 1;
    }
    *cell(host, "shown") = u64::from(full == 1);
    let burst = *cell(host, "burst");
    let has_query = *cell(host, "query") != 0;
    *host.port(COMMAND) =
        u64::from(full == 1) | u64::from(is_busy) << 1 | burst << 4 | u64::from(has_query) << 5;
}

pub(crate) fn react(host: &mut Simulator, location: Location, written: Option<u64>) {
    match (location, written) {
        (Location::Port { address: COMMAND }, None) => report(host),
        (Location::Port { address: DATA }, None) => {
            assert_eq!(*cell(host, "full"), 1, "read before the output was ready");
            *cell(host, "full") = 0;
            *cell(host, "shown") = 0;
            *host.port(DATA) = *cell(host, "output");
        }
        (
            Location::Port {
                address: COMMAND | DATA,
            },
            Some(value),
        ) => {
            assert_eq!(*cell(host, "busy"), 0, "written before the input was empty");
            assert_eq!(*cell(host, "shown"), 0, "written over an answer");
            *cell(host, "busy") = LAZINESS;
            if location == (Location::Port { address: COMMAND }) {
                begin(host, value);
            } else {
                advance(host, value);
            }
        }
        _ => {}
    }
}

pub(crate) fn controller() -> EmbeddedController {
    EmbeddedController::new(
        Location::Port { address: COMMAND },
        Location::Port { address: DATA },
    )
}

fn chip() -> Simulator {
    Simulator {
        react: Some(react),
        ..Simulator::default()
    }
}

#[test]
fn registers_are_read_and_written() {
    let mut host = chip();
    for address in [0, 1, 0x7F, 0xFF] {
        controller().write(&mut host, address, !address).unwrap();
        assert_eq!(host.load(MEMORY + u64::from(address), 1), [!address]);
        assert_eq!(controller().read(&mut host, address), Ok(!address));
    }
}

#[test]
fn bursts_begin_and_end() {
    let mut host = chip();
    controller().begin_burst(&mut host).unwrap();
    let status = controller().status(&mut host).unwrap();
    assert!(status.is_bursting);
    assert_eq!(controller().read(&mut host, 9), Ok(0));
    controller().end_burst(&mut host).unwrap();
    assert!(!controller().status(&mut host).unwrap().is_bursting);
}

#[test]
fn the_boot_table_locates_the_ports() {
    let table = EmbeddedControllerBoot {
        control: address(AddressSpace::SystemPort, 8, COMMAND),
        data: address(AddressSpace::SystemPort, 8, DATA),
        identifier: 0,
        event: 0x17,
        path: Text::from("\\_SB.EC0"),
    };
    let controller = EmbeddedController::from_table(&table).unwrap();
    let mut host = chip();
    host.store(MEMORY + 5, &[0x5A]);
    assert_eq!(controller.read(&mut host, 5), Ok(0x5A));
}

#[test]
fn a_dead_controller_is_given_up() {
    let mut host = Simulator::default();
    assert_eq!(controller().read(&mut host, 0), Err(Error::TimeExhausted));
    assert!(host.clock < 10_000_000);
    *host.port(COMMAND) = 2;
    assert_eq!(
        controller().write(&mut host, 0, 0),
        Err(Error::TimeExhausted)
    );
    assert_eq!(
        controller().status(&mut host),
        Ok(ControllerStatus {
            has_input: true,
            ..ControllerStatus::default()
        })
    );
    host.react = Some(|host, _, _| {
        *host.port(COMMAND) = 1;
        *host.port(DATA) = 0x77;
    });
    assert_eq!(
        controller().begin_burst(&mut host),
        Err(Error::DeviceFailure)
    );
}

#[test]
fn a_late_answer_never_passes_for_the_next_one() {
    for delay in 1..=4 {
        let mut host = chip();
        host.store(MEMORY + 5, &[0x5A]);
        answer(&mut host, 0x77);
        *cell(&mut host, "full") = delay;
        assert_eq!(controller().read(&mut host, 5), Ok(0x5A));
    }
}

fn queries() -> impl Term {
    device(
        "EC0",
        (
            name("MARK", 0_u64),
            method("_Q17", 0, store(0x17_u64, "MARK")),
            method("_QFF", 0, store(1_u64, "MISS")),
            name("COUN", 0_u64),
            method("_Q33", 0, Operation::Increment.of(("COUN",))),
        ),
    )
}

#[test]
fn queries_run_their_methods() {
    let mut laboratory = Laboratory {
        host: chip(),
        ..Laboratory::new(queries())
    };
    let (mut machine, host) = laboratory.boot();
    let device = machine.find(Node::ROOT, "EC0").unwrap();
    *cell(host, "query") = 0x17_44_FF;
    controller().service(&mut machine, host, device).unwrap();
    let mark = machine.find(device, "MARK").unwrap();
    assert_eq!(machine.object(mark).unwrap().integer(), Ok(0x17));
    assert_eq!(host.faults.len(), 1);
    assert!(!controller().status(host).unwrap().has_event);
    *cell(host, "command") = 0x55;
    controller().service(&mut machine, host, device).unwrap();
    assert_eq!(*cell(host, "command"), 0x55, "an idle controller was asked");
    assert_eq!(controller().query(host), Ok(None));
}

#[test]
fn queries_that_cannot_run_are_reported_after_the_others() {
    let mut laboratory = Laboratory {
        host: chip(),
        ..Laboratory::new(queries())
    };
    let (mut machine, host) = laboratory.boot();
    let device = machine.find(Node::ROOT, "EC0").unwrap();
    exhaust(&mut machine);
    *cell(host, "query") = 0x44_17;
    let outcome = controller().service(&mut machine, host, device);
    assert_eq!(outcome, Err(Error::MemoryExhausted));
    assert_eq!(*cell(host, "query"), 0);
}

#[test]
fn a_query_of_zero_ends_the_service() {
    let mut laboratory = Laboratory {
        host: chip(),
        ..Laboratory::new(queries())
    };
    let (mut machine, host) = laboratory.boot();
    let device = machine.find(Node::ROOT, "EC0").unwrap();
    *cell(host, "query") = 0x17_00;
    controller().service(&mut machine, host, device).unwrap();
    assert_eq!(*cell(host, "query"), 0x17);
    let mark = machine.find(device, "MARK").unwrap();
    assert_eq!(machine.object(mark), Ok(Object::Integer(0)));
}

#[test]
fn an_endless_stream_of_queries_ends() {
    let mut laboratory = Laboratory {
        host: Simulator {
            react: Some(|host, location, written| {
                *cell(host, "query") = 0x33;
                react(host, location, written);
            }),
            ..Simulator::default()
        },
        ..Laboratory::new(queries())
    };
    let (mut machine, host) = laboratory.boot();
    let device = machine.find(Node::ROOT, "EC0").unwrap();
    let outcome = controller().service(&mut machine, host, device);
    assert_eq!(outcome, Ok(()));
    let count = machine.find(device, "COUN").unwrap();
    assert_eq!(machine.object(count), Ok(Object::Integer(256)));
}

#[test]
fn gremlins_cannot_hold_the_controller() {
    let mut laboratory = Laboratory::new(queries());
    let (mut machine, _) = laboratory.boot();
    let device = machine.find(Node::ROOT, "EC0").unwrap();
    Gremlin::torment(|gremlin| {
        let controller = controller();
        controller.begin_burst(gremlin).ok();
        controller.write(gremlin, 1, 2).ok();
        controller.read(gremlin, 1).ok();
        controller.end_burst(gremlin).ok();
        assert_ne!(controller.query(gremlin), Ok(Some(0)));
        controller.service(&mut machine, gremlin, device).ok();
    });
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ControllerStatus {
            has_output = 0,
            has_input = 1,
            was_command = 3,
            is_bursting = 4,
            has_event = 5,
            has_management_event = 6,
        }
    }
}
