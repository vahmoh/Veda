// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of performance states: registers, the state table and its limits.

use acpi::Error;
use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::processor::performance::{
    ControlRegisters, PerformanceState, ProcessorNotification,
};
use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::foundation::platform::Location;
use acpi::machine::sequence::Sequence;

use crate::machine::host::{Gremlin, Simulator};
use crate::{answers, codes, declares, name, recording};

const STATE: PerformanceState = PerformanceState {
    megahertz: 2_400,
    milliwatts: 15_000,
    transition_microseconds: 10,
    bus_master_microseconds: 10,
    control: 0x18,
    status: 0x99,
};

const fn register(address: u64) -> GenericAddress {
    GenericAddress {
        space: AddressSpace::SystemPort,
        width: 16,
        offset: 0,
        access: AccessSize::Word,
        address,
    }
}

#[test]
fn processors_have_performance_states() {
    let registers = ControlRegisters {
        control: register(0x880),
        status: register(0x882),
    };
    let state = |megahertz, control| PerformanceState {
        megahertz,
        milliwatts: 15_000,
        transition_microseconds: 10,
        bus_master_microseconds: 10,
        control,
        status: control,
    };
    let states = [state(3_600, 0x24), state(800, 0x08)];
    let slow = Package((800_u16, 15_000_u16, 10_u8, 10_u8, 8_u8, 8_u8));
    answers! {
        Device,
        (
            name("_PCT", registers),
            name("_PSS", Package((states[0], slow))),
            name("_PPC", 1_u8),
            name("_PDL", 2_u8),
            recording("_PDC", 1, 0_u8),
            name("_PPE", 0_u8),
        ),
        performance_registers() => registers,
        performance_states() => Sequence::new(&states),
        highest_performance_state() => 1,
        lowest_performance_state() => 2,
        announce_processor_support(&[1, 0, 0, 0, 0xFF]) => (); "Buffer([01, 00, 00, 00, FF])",
        error_polling_milliseconds() => 0,
    }
    declares! {
        ControlRegisters: registers,
        PerformanceState: states[0],
    }
    let excursion = ProcessorNotification::from(0x84);
    assert_eq!(excursion, ProcessorNotification::MinimumExcursion);
}

#[test]
fn transitions_are_confirmed() {
    fn react(host: &mut Simulator, location: Location, written: Option<u64>) {
        if written.is_none() && location == (Location::Port { address: 0x882 }) {
            let value = *host.port(0x882);
            *host.port(0x882) = if value > 0x9A { value - 1 } else { 0x99 };
        }
    }
    let registers = ControlRegisters {
        control: register(0x880),
        status: register(0x882),
    };
    let mut host = Simulator {
        react: Some(react),
        is_recording: true,
        ..Simulator::default()
    };
    *host.port(0x882) = 0x9D;
    assert_eq!(STATE.enter(&mut host, &registers), Ok(()));
    let accesses: Vec<_> = host
        .journal
        .iter()
        .filter(|entry| !entry.starts_with("stall"))
        .collect();
    let control = "write Port { address: 2176 } Word = 0x18";
    let status = "read Port { address: 2178 } Word = 0x99";
    assert_eq!(accesses.first().unwrap().as_str(), control);
    assert_eq!(accesses.last().unwrap().as_str(), status);
    assert_eq!(accesses.len(), 5);
}

#[test]
fn slow_transitions_get_the_time_they_announce() {
    fn react(host: &mut Simulator, location: Location, _: Option<u64>) {
        if location == (Location::Port { address: 0x882 }) && host.clock > 5_000_000 {
            *host.port(0x882) = 0x99;
        }
    }
    let registers = ControlRegisters {
        control: register(0x880),
        status: register(0x882),
    };
    let enter = |transition_microseconds| {
        let mut host = Simulator {
            react: Some(react),
            ..Simulator::default()
        };
        let state = PerformanceState {
            transition_microseconds,
            ..STATE
        };
        state.enter(&mut host, &registers)
    };
    assert_eq!(enter(500_000), Ok(()));
    assert_eq!(enter(400_000), Err(Error::TimeExhausted));
}

#[test]
fn transitions_that_fail_are_noticed() {
    let registers = ControlRegisters {
        control: register(0x880),
        status: register(0x882),
    };
    let mut host = Simulator::default();
    let outcome = STATE.enter(&mut host, &registers);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    assert_eq!(*host.port(0x880), 0x18);
    let endless = PerformanceState {
        transition_microseconds: u32::MAX,
        ..STATE
    };
    let outcome = endless.enter(&mut host, &registers);
    assert_eq!(outcome, Err(Error::TimeExhausted));
    let uncontrolled = ControlRegisters {
        control: GenericAddress::ABSENT,
        ..registers
    };
    let outcome = STATE.enter(&mut host, &uncontrolled);
    assert_eq!(outcome, Err(Error::Unsupported));
    host.failure = Some(Error::DeviceFailure);
    let outcome = STATE.enter(&mut host, &registers);
    assert_eq!(outcome, Err(Error::DeviceFailure));
}

#[test]
fn only_the_described_half_of_a_status_counts() {
    let wide = |address| GenericAddress {
        space: AddressSpace::FixedHardware,
        width: 64,
        offset: 0,
        access: AccessSize::Undefined,
        address,
    };
    let registers = ControlRegisters {
        control: wide(0x199),
        status: wide(0x198),
    };
    let mut host = Simulator::default();
    let status = Location::FixedHardware { address: 0x198 };
    *host.register(status) = 0x2B07_0000_0000_0099;
    assert_eq!(STATE.enter(&mut host, &registers), Ok(()));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        ProcessorNotification: u64 {
            PerformanceLimitChange = 0x80,
            IdleStateChange = 0x81,
            ThrottlingLimitChange = 0x82,
            GuaranteedPerformanceChange = 0x83,
            MinimumExcursion = 0x84,
            HighestPerformanceChange = 0x85,
        }
    }
}

#[test]
fn gremlins_cannot_hold_a_transition() {
    let registers = ControlRegisters {
        control: register(0x880),
        status: register(0x882),
    };
    Gremlin::torment(|gremlin| {
        STATE.enter(gremlin, &registers).ok();
    });
}
