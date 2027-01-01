// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of idle states: both state tables, dependencies between devices and constraints.

use acpi::Error;
use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::processor::idle::{
    IdleConstraint, IdleConstraints, IdleDependencies, IdleState, IdleStates, ResidencyFlags,
    ResidencyState, ResidencyStates,
};
use acpi::device::processor::quantity::Quantity;
use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::machine::sequence::Sequence;
use acpi::machine::shape::Named;

use crate::{answers, assemble, declares, name, path, positions};

const REGISTER: GenericAddress = GenericAddress {
    space: AddressSpace::FixedHardware,
    width: 1,
    offset: 2,
    access: AccessSize::Byte,
    address: 0x20,
};

const STATE: IdleState = IdleState {
    register: REGISTER,
    kind: 3,
    latency_microseconds: 133,
    milliwatts: Some(100),
};

#[test]
fn idle_states_are_counted() {
    let states = [STATE, STATE];
    let idle = IdleStates {
        states: Sequence::new(&states),
    };
    let residency = [ResidencyState {
        minimum_residency_microseconds: 1_000,
        wake_latency_microseconds: 200,
        flags: ResidencyFlags { is_enabled: true },
        lost_context: 1,
        residency_counter_hertz: 0,
        deepest_parent_state: 2,
        entry: Quantity::Number(0x4000_0003),
        residency_counter: Quantity::Register(REGISTER),
        usage_counter: Quantity::ABSENT,
        name: "retention".into(),
    }];
    let written = Package((0_u8, 1_u8, 1_u8, residency));
    let residency = ResidencyStates {
        level: 1,
        states: Sequence::new(&residency),
    };
    answers! {
        Device, (name("_CST", idle), name("_LPI", residency)),
        idle_states() => idle,
        residency_states() => residency,
    }
    declares! {
        IdleStates<'_>: idle,
        ResidencyStates<'_>: residency => written,
        IdleState: STATE,
    }
}

#[test]
fn idle_states_depend_on_devices() {
    let path = path("\\DEV1");
    let dependencies = Package((0_u8, Package(()), Package((path, path)), Package((path,))));
    let constraints = IdleConstraints {
        revision: 0,
        pairs: Sequence::new(&[IdleConstraint {
            device: 1,
            state: 3,
        }]),
    };
    answers! {
        Device, (name("_RDI", dependencies), name("_LPD", constraints)), |resource|
        idle_dependencies() => IdleDependencies {
            states: Sequence::new(&[
                Sequence::default(),
                Sequence::new(&[resource, resource]),
                Sequence::new(&[resource]),
            ]),
        },
        idle_constraints() => constraints,
    }
    declares! {
        IdleConstraints<'_>: constraints,
    }
    let resources = [Named::Path(path)];
    let states = [Sequence::new(&resources)];
    let dependencies = IdleDependencies {
        states: Sequence::new(&states),
    };
    let written = Package((0_u8, Package((path,))));
    assert_eq!(assemble(dependencies), assemble(written));
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ResidencyFlags {
            is_enabled = 0,
        }
    }
}

#[test]
fn entries_of_enclosing_levels_compose() {
    let core = Quantity::Register(REGISTER);
    let advanced = |address| {
        Quantity::Register(GenericAddress {
            address,
            ..REGISTER
        })
    };
    let cluster = Quantity::Number(0x100);
    let system = Quantity::Number(0x1000);
    let level = Quantity::Number(2);
    let composed = [cluster, system, level]
        .into_iter()
        .try_fold(core, Quantity::compose);
    assert_eq!(composed, Ok(advanced(0x1122)));
    let automatic = Quantity::Number(0);
    assert_eq!(core.compose(automatic), Ok(core));
    assert_eq!(core.compose(advanced(0x40)), Ok(advanced(0x40)));
    assert_eq!(cluster.compose(system), Ok(Quantity::Number(0x1100)));
    let last = Quantity::Number(u64::MAX - 0x20);
    assert_eq!(core.compose(last), Ok(advanced(u64::MAX)));
    assert_eq!(cluster.compose(last), Err(Error::ValueOutOfRange));
    let beyond = Quantity::Number(u64::MAX - 0x1F);
    assert_eq!(core.compose(beyond), Err(Error::ValueOutOfRange));
}
