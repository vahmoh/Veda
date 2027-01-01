// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of device power states: transitions, sleeping limits, wake sources and arming.

use acpi::Error;
use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::platform::event::{BlockEvent, EventSource};
use acpi::device::power::state::{PowerState, WakeCapability};
use acpi::hardware::sleep::SystemState;
use acpi::machine::sequence::Sequence;

use crate::{Laboratory, answers, locate, name, path, recording};

#[test]
fn devices_have_power_states() {
    answers! {
        Device,
        (
            name("_PSC", 3_u8),
            name("_DSC", 2_u8),
            recording("_PS0", 0, 0_u8),
            recording("_PS3", 0, 0_u8),
            name("_S0W", 4_u8),
            name("_S3D", 3_u8),
            recording("_PSE", 1, 0_u8),
            recording("_DSW", 3, 0_u8),
            recording("_PSW", 1, 0_u8),
        ),
        power_state() => PowerState::HotOff,
        deepest_configuration_state() => PowerState::DeepSleep,
        set_power_state(PowerState::FullyOn) => (); "",
        set_power_state(PowerState::ColdOff) => (); "",
        deepest_waking_state(SystemState::Working) => PowerState::ColdOff,
        shallowest_state(SystemState::Suspension) => PowerState::HotOff,
        set_enumeration_power(true) => (); "0x1",
        arm_wake(true, SystemState::Suspension, PowerState::HotOff) => (); "0x1, 0x3, 0x3",
        arm_plain_wake(false) => (); "0x0",
    }
}

#[test]
fn devices_wake_the_system() {
    let path = path("\\DEV1");
    answers! {
        Device, name("_PRW", Package((0x0D_u8, 4_u8, path))), |resource|
        wake_capability() => WakeCapability {
            source: EventSource::Fixed(0x0D),
            deepest_state: SystemState::Hibernation,
            resources: Sequence::new(&[resource]),
        },
    }
    answers! {
        Device, name("_PRW", Package((Package((path, 2_u8)), 3_u8))), |block|
        wake_capability() => WakeCapability {
            source: EventSource::Block(BlockEvent {
                block,
                event: 2,
            }),
            deepest_state: SystemState::Suspension,
            resources: Sequence::default(),
        },
    }
}

#[test]
fn unknown_states_have_no_methods() {
    let mut laboratory = Laboratory::with_device(&name("_IRC", 0_u8));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let unknown = device.set_power_state(&mut machine, host, PowerState::Unknown(5));
    assert_eq!(unknown, Err(Error::ValueOutOfRange));
    let unknown = device.shallowest_state(&mut machine, host, SystemState::Unknown(200));
    assert_eq!(unknown, Err(Error::InvalidText));
    let unknown = device.deepest_waking_state(&mut machine, host, SystemState::Unknown(9));
    assert_eq!(unknown, Ok(None));
    assert!(device.has_inrush_current(&machine));
    let other = Device::new(locate(&machine, "DEV1"));
    assert!(!other.has_inrush_current(&machine));
    assert!(!other.can_wake(&machine));
    let mut laboratory = Laboratory::with_device(&name("_PRW", Package((1_u8, 4_u8))));
    let (machine, _) = laboratory.boot();
    assert!(Device::new(locate(&machine, "DEV0")).can_wake(&machine));
}
