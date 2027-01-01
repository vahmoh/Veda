// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of throttling states: registers, the state table and its limits.

use acpi::Error;
use acpi::device::Device;
use acpi::device::processor::performance::ControlRegisters;
use acpi::device::processor::throttling::ThrottlingState;
use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::machine::sequence::Sequence;

use crate::machine::host::Simulator;
use crate::{answers, declares, name};

#[test]
fn processors_can_be_throttled() {
    let register = GenericAddress {
        space: AddressSpace::SystemPort,
        width: 4,
        offset: 1,
        access: AccessSize::DoubleWord,
        address: 0x1810,
    };
    let registers = ControlRegisters {
        control: register,
        status: GenericAddress::ABSENT,
    };
    let states = [ThrottlingState {
        percent: 88,
        milliwatts: 900,
        transition_microseconds: 0,
        control: 0x0F,
        status: 0,
    }];
    let states = Sequence::new(&states);
    answers! {
        Device,
        (
            name("_PTC", registers),
            name("_TSS", states),
            name("_TPC", 0_u8),
            name("_TDL", 7_u8),
        ),
        throttling_registers() => registers,
        throttling_states() => states,
        highest_throttling_state() => 0,
        lowest_throttling_state() => 7,
    }
    declares! {
        Sequence<'_, ThrottlingState>: states,
    }
}

#[test]
fn some_transitions_confirm_nothing() {
    let register = |address| GenericAddress {
        space: AddressSpace::SystemPort,
        width: 4,
        offset: 1,
        access: AccessSize::Byte,
        address,
    };
    let registers = ControlRegisters {
        control: register(0x1810),
        status: register(0x1814),
    };
    let state = ThrottlingState {
        percent: 50,
        milliwatts: 0,
        transition_microseconds: 5,
        control: 0x0C,
        status: 0,
    };
    let mut host = Simulator::default();
    *host.port(0x1810) = 0x81;
    *host.port(0x1814) = 0xFF;
    assert_eq!(state.enter(&mut host, &registers), Ok(()));
    assert_eq!(*host.port(0x1810), 0x99);
    let confirmed = ThrottlingState {
        status: 0x0F,
        ..state
    };
    assert_eq!(confirmed.enter(&mut host, &registers), Ok(()));
    let unconfirmed = ThrottlingState {
        status: 0x0E,
        ..state
    };
    let outcome = unconfirmed.enter(&mut host, &registers);
    assert_eq!(outcome, Err(Error::TimeExhausted));
}
