// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the fixed hardware on a simulated chipset, in its classic and its reduced form.

use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::foundation::error::Error;
use acpi::foundation::platform::Location;
use acpi::hardware::fixed::{FixedEvents, FixedHardware, Request};
use acpi::table::system::fixed::{ExtendedBlocks, FixedDescription, FixedFeatures};

use crate::machine::host::{Gremlin, Pendulum, Simulator};

pub(crate) const STATUS: u64 = 0x400;
pub(crate) const ENABLE: u64 = 0x402;
pub(crate) const CONTROL: u64 = 0x404;
const SECOND_STATUS: u64 = 0x410;
const SECOND_ENABLE: u64 = 0x412;
const SECOND_CONTROL: u64 = 0x414;
const COMMAND: u64 = 0xB2;

pub(crate) fn address(space: AddressSpace, width: u8, address: u64) -> GenericAddress {
    GenericAddress {
        space,
        width,
        offset: 0,
        access: AccessSize::Undefined,
        address,
    }
}

pub(crate) fn description() -> FixedDescription {
    FixedDescription {
        command_port: 0xB2,
        enable_command: 0xE1,
        disable_command: 0xD1,
        hibernate_command: 0x54,
        performance_command: 0x50,
        idle_command: 0x1D,
        first_event_block: 0x400,
        first_control_block: 0x404,
        auxiliary_control_block: 0x450,
        timer_block: 0x408,
        first_general_block: 0x420,
        second_general_block: 0x430,
        event_length: 4,
        first_general_length: 4,
        second_general_length: 2,
        second_general_base: 0x20,
        features: FixedFeatures {
            has_reset_register: true,
            has_express_wake: true,
            ..FixedFeatures::default()
        },
        reset_register: Some(address(AddressSpace::SystemPort, 8, 0xCF9)),
        reset_value: Some(6),
        extended: Some(ExtendedBlocks::default()),
        ..FixedDescription::default()
    }
}

pub(crate) fn reduced_description() -> FixedDescription {
    FixedDescription {
        features: FixedFeatures {
            is_hardware_reduced: true,
            ..FixedFeatures::default()
        },
        extended: Some(ExtendedBlocks::default()),
        sleep_control: Some(address(AddressSpace::SystemMemory, 8, 0x500)),
        sleep_status: Some(address(AddressSpace::SystemMemory, 8, 0x501)),
        ..FixedDescription::default()
    }
}

pub(crate) fn chipset() -> Simulator {
    let clearing = [STATUS, SECOND_STATUS, 0x420, 0x421, 0x430];
    Simulator {
        clearing: clearing.map(|address| Location::Port { address }).to_vec(),
        ..Simulator::default()
    }
}

fn split_description() -> FixedDescription {
    FixedDescription {
        second_event_block: 0x410,
        second_control_block: 0x414,
        ..description()
    }
}

#[test]
fn events_are_merged_and_cleared_in_both_blocks() {
    let hardware = FixedHardware::new(&split_description());
    let mut host = chipset();
    *host.port(STATUS) = 0x0901;
    *host.port(SECOND_STATUS) = 0x8420;
    let expected = FixedEvents {
        timer: true,
        global_lock: true,
        power_button: true,
        clock: true,
        wake: true,
        ..FixedEvents::default()
    };
    let events = hardware.events(&mut host).unwrap();
    assert_eq!(events, expected);
    hardware.clear_events(&mut host, events).unwrap();
    assert_eq!(*host.port(STATUS), 0x0800);
    assert_eq!(*host.port(SECOND_STATUS), 0);
}

#[test]
fn enabling_keeps_reserved_bits_and_inverts_express_wake() {
    let hardware = FixedHardware::new(&split_description());
    let mut host = chipset();
    *host.port(ENABLE) = 0x1002;
    let events = FixedEvents {
        power_button: true,
        sleep_button: true,
        express_wake: true,
        ..FixedEvents::default()
    };
    hardware.set_enabled_events(&mut host, events).unwrap();
    assert_eq!(*host.port(ENABLE), 0x1302);
    assert_eq!(*host.port(SECOND_ENABLE), 0x0300);
    assert_eq!(hardware.enabled_events(&mut host), Ok(events));
    let every = FixedEvents {
        timer: true,
        global_lock: true,
        clock: true,
        ..events
    };
    hardware.set_enabled_events(&mut host, every).unwrap();
    assert_eq!(*host.port(ENABLE), 0x1723);
    assert_eq!(hardware.enabled_events(&mut host), Ok(every));
    hardware
        .set_enabled_events(&mut host, FixedEvents::default())
        .unwrap();
    assert_eq!(*host.port(ENABLE), 0x5002);
    assert_eq!(
        hardware.enabled_events(&mut host),
        Ok(FixedEvents::default())
    );
}

#[test]
fn only_enabled_events_are_taken() {
    let hardware = FixedHardware::new(&description());
    let mut host = chipset();
    *host.port(STATUS) = 0x8301;
    *host.port(ENABLE) = 0x0100;
    let expected = FixedEvents {
        power_button: true,
        ..FixedEvents::default()
    };
    assert_eq!(hardware.take_events(&mut host), Ok(expected));
    assert_eq!(*host.port(STATUS), 0x8201);
    host.is_recording = true;
    assert_eq!(hardware.take_events(&mut host), Ok(FixedEvents::default()));
    let is_write = |entry: &String| entry.starts_with("write");
    assert!(!host.journal.iter().any(is_write), "{:?}", host.journal);
    *host.port(ENABLE) = 1;
    assert!(hardware.take_events(&mut host).unwrap().timer);
    assert_eq!(*host.port(STATUS), 0x8200);
}

fn react_to_command(host: &mut Simulator, location: Location, written: Option<u64>) {
    if location == (Location::Port { address: COMMAND }) {
        match written {
            Some(0xE1) => *host.port(CONTROL) |= 1,
            Some(0xD1) => *host.port(CONTROL) &= !1,
            _ => {}
        }
    }
}

#[test]
fn the_firmware_hands_the_hardware_over_and_takes_it_back() {
    let hardware = FixedHardware::new(&description());
    let mut host = Simulator {
        react: Some(react_to_command),
        ..chipset()
    };
    assert_eq!(hardware.is_enabled(&mut host), Ok(false));
    hardware.enable(&mut host).unwrap();
    assert_eq!(hardware.is_enabled(&mut host), Ok(true));
    *host.port(COMMAND) = 0;
    hardware.enable(&mut host).unwrap();
    assert_eq!(*host.port(COMMAND), 0);
    hardware.disable(&mut host).unwrap();
    assert_eq!(hardware.is_enabled(&mut host), Ok(false));
}

#[test]
fn deaf_firmware_cannot_hang_the_switch() {
    let hardware = FixedHardware::new(&description());
    let mut host = chipset();
    assert_eq!(hardware.enable(&mut host), Err(Error::TimeExhausted));
    assert!(host.clock >= 30_000_000);
    let mut frozen = Simulator {
        is_frozen: true,
        ..chipset()
    };
    frozen.react = Some(|host, _, _| host.clock = 0);
    assert_eq!(hardware.enable(&mut frozen), Err(Error::TimeExhausted));
    let mut pendulum = Pendulum::default();
    assert_eq!(hardware.enable(&mut pendulum), Err(Error::TimeExhausted));
}

#[test]
fn machines_without_a_command_port_are_always_enabled() {
    let hardware = FixedHardware::new(&FixedDescription {
        command_port: 0,
        ..description()
    });
    let mut host = chipset();
    assert_eq!(hardware.is_enabled(&mut host), Ok(true));
    assert_eq!(hardware.enable(&mut host), Ok(()));
    assert_eq!(hardware.disable(&mut host), Err(Error::Unsupported));
    assert_eq!(
        hardware.request(&mut host, Request::Hibernate),
        Err(Error::Unsupported)
    );
    let silent = FixedHardware::new(&FixedDescription {
        enable_command: 0,
        disable_command: 0,
        ..description()
    });
    assert_eq!(silent.enable(&mut host), Err(Error::Unsupported));
}

#[test]
fn requests_reach_the_command_port() {
    let hardware = FixedHardware::new(&description());
    let mut host = chipset();
    for (request, command) in [
        (Request::Hibernate, 0x54),
        (Request::TakePerformanceControl, 0x50),
        (Request::TakeIdleControl, 0x1D),
    ] {
        hardware.request(&mut host, request).unwrap();
        assert_eq!(*host.port(COMMAND), command);
    }
    let unable = FixedHardware::new(&FixedDescription {
        hibernate_command: 0,
        ..description()
    });
    assert_eq!(
        unable.request(&mut host, Request::Hibernate),
        Err(Error::Unsupported)
    );
}

#[test]
fn the_first_machines_know_fewer_requests() {
    let hardware = FixedHardware::new(&FixedDescription {
        extended: None,
        ..description()
    });
    let mut host = chipset();
    for request in [Request::TakePerformanceControl, Request::TakeIdleControl] {
        let outcome = hardware.request(&mut host, request);
        assert_eq!(outcome, Err(Error::Unsupported));
    }
    assert_eq!(*host.port(COMMAND), 0);
    hardware.request(&mut host, Request::Hibernate).unwrap();
    assert_eq!(*host.port(COMMAND), 0x54);
}

#[test]
fn reduced_hardware_has_none_of_the_classic_registers() {
    let mut description = split_description();
    description.features.is_hardware_reduced = true;
    let hardware = FixedHardware::new(&description);
    let mut host = Simulator {
        is_recording: true,
        ..chipset()
    };
    assert_eq!(hardware.is_enabled(&mut host), Ok(true));
    let nothing = FixedEvents::default();
    assert_eq!(hardware.events(&mut host), Ok(nothing));
    assert_eq!(hardware.enabled_events(&mut host), Ok(nothing));
    assert_eq!(hardware.release_global_lock(&mut host), Ok(()));
    assert_eq!(
        hardware.request(&mut host, Request::Hibernate),
        Err(Error::Unsupported)
    );
    assert_eq!(
        hardware.allow_arbitration(&mut host, true),
        Err(Error::Unsupported)
    );
    assert_eq!(host.journal, Vec::<String>::new());
}

#[test]
fn event_blocks_are_split_in_the_middle() {
    for (event_length, enable) in [(0, 0x402), (2, 0x402), (4, 0x402), (8, 0x404)] {
        let hardware = FixedHardware::new(&FixedDescription {
            event_length,
            ..description()
        });
        let mut host = chipset();
        *host.port(enable) = 0x0101;
        let events = hardware.enabled_events(&mut host).unwrap();
        assert!(events.timer && events.power_button, "{event_length}");
    }
}

#[test]
fn control_bits_change_one_at_a_time() {
    let hardware = FixedHardware::new(&description());
    let mut host = chipset();
    *host.port(CONTROL) = 0x0201;
    hardware.reload_on_bus_master(&mut host, true).unwrap();
    assert_eq!(*host.port(CONTROL), 0x0203);
    hardware.release_global_lock(&mut host).unwrap();
    assert_eq!(*host.port(CONTROL), 0x0207);
    hardware.reload_on_bus_master(&mut host, false).unwrap();
    assert_eq!(*host.port(CONTROL), 0x0205);
    hardware.allow_arbitration(&mut host, false).unwrap();
    assert_eq!(*host.port(0x450), 1);
    hardware.allow_arbitration(&mut host, true).unwrap();
    assert_eq!(*host.port(0x450), 0);
    let bare = FixedHardware::new(&FixedDescription {
        auxiliary_control_block: 0,
        ..description()
    });
    assert_eq!(
        bare.allow_arbitration(&mut host, true),
        Err(Error::Unsupported)
    );
}

#[test]
fn sleep_types_reach_their_own_blocks() {
    let hardware = FixedHardware::new(&split_description());
    let mut host = chipset();
    *host.port(CONTROL) = 0x3C01;
    *host.port(SECOND_CONTROL) = 0x0200;
    hardware.select_sleep(&mut host, [5, 2]).unwrap();
    assert_eq!(*host.port(CONTROL), 0x1401);
    assert_eq!(*host.port(SECOND_CONTROL), 0x0A00);
    hardware.start_sleep(&mut host, [5, 0xFA]).unwrap();
    assert_eq!(*host.port(CONTROL), 0x3401);
    assert_eq!(*host.port(SECOND_CONTROL), 0x2A00);
    *host.port(STATUS) = 0x8001;
    assert_eq!(hardware.has_woken(&mut host), Ok(true));
    hardware.clear_wake(&mut host).unwrap();
    assert_eq!(*host.port(STATUS), 1);
    assert_eq!(hardware.has_woken(&mut host), Ok(false));
}

#[test]
fn reduced_hardware_sleeps_through_its_own_registers() {
    let hardware = FixedHardware::new(&reduced_description());
    let mut host = Simulator::default();
    assert!(hardware.is_reduced());
    assert_eq!(hardware.is_enabled(&mut host), Ok(true));
    hardware.select_sleep(&mut host, [5, 1]).unwrap();
    assert_eq!(host.load(0x500, 1), [5 << 2]);
    hardware.start_sleep(&mut host, [5, 1]).unwrap();
    assert_eq!(host.load(0x500, 1), [5 << 2 | 1 << 5]);
    host.store(0x501, &[0x7F]);
    assert_eq!(hardware.has_woken(&mut host), Ok(false));
    host.store(0x501, &[0x80]);
    assert_eq!(hardware.has_woken(&mut host), Ok(true));
    hardware.clear_wake(&mut host).unwrap();
    assert_eq!(host.load(0x501, 1), [0x80]);
    assert_eq!(hardware.events(&mut host), Ok(FixedEvents::default()));
    let bare = FixedHardware::new(&FixedDescription {
        sleep_control: None,
        sleep_status: Some(GenericAddress::ABSENT),
        ..reduced_description()
    });
    assert_eq!(bare.start_sleep(&mut host, [0, 0]), Err(Error::Unsupported));
    assert_eq!(bare.has_woken(&mut host), Err(Error::Unsupported));
    assert_eq!(bare.clear_wake(&mut host), Err(Error::Unsupported));
}

#[test]
fn resets_need_a_promise() {
    let mut host = chipset();
    FixedHardware::new(&description()).reset(&mut host).unwrap();
    assert_eq!(*host.port(0xCF9), 6);
    let silent = FixedHardware::new(&FixedDescription {
        features: FixedFeatures::default(),
        ..description()
    });
    assert_eq!(silent.reset(&mut host), Err(Error::Unsupported));
}

#[test]
fn extended_blocks_take_precedence() {
    let block = address(AddressSpace::SystemMemory, 32, 0x9000);
    let hardware = FixedHardware::new(&FixedDescription {
        extended: Some(ExtendedBlocks {
            first_event: block,
            ..ExtendedBlocks::default()
        }),
        ..description()
    });
    let mut host = chipset();
    host.store(0x9000, &[0, 1]);
    *host.port(CONTROL) = 1;
    assert!(hardware.events(&mut host).unwrap().power_button);
    assert_eq!(hardware.is_enabled(&mut host), Ok(true));
}

#[test]
fn machines_without_registers_have_no_sleep() {
    let hardware = FixedHardware::new(&FixedDescription::default());
    let mut host = chipset();
    assert_eq!(
        hardware.select_sleep(&mut host, [0, 0]),
        Err(Error::Unsupported)
    );
    assert_eq!(hardware.events(&mut host), Ok(FixedEvents::default()));
    assert_eq!(hardware.reset(&mut host), Err(Error::Unsupported));
}

#[test]
fn machines_without_express_wake_have_no_such_event() {
    let mut description = split_description();
    description.features.has_express_wake = false;
    let hardware = FixedHardware::new(&description);
    let mut host = chipset();
    let events = FixedEvents {
        sleep_button: true,
        ..FixedEvents::default()
    };
    let asked = FixedEvents {
        express_wake: true,
        ..events
    };
    for reserved in [0, 0x4000] {
        for events in [asked, events] {
            *host.port(ENABLE) = reserved;
            hardware.set_enabled_events(&mut host, events).unwrap();
            assert_eq!(*host.port(ENABLE) & 0x4000, reserved);
        }
    }
    assert_eq!(hardware.enabled_events(&mut host), Ok(events));
}

#[test]
fn gremlins_cannot_hold_the_fixed_hardware() {
    for description in [split_description(), reduced_description()] {
        let hardware = FixedHardware::new(&description);
        Gremlin::torment(|gremlin| {
            hardware.enable(gremlin).ok();
            hardware.request(gremlin, Request::Hibernate).ok();
            hardware.take_events(gremlin).ok();
            let events = FixedEvents::default();
            hardware.set_enabled_events(gremlin, events).ok();
            hardware.release_global_lock(gremlin).ok();
            hardware.reload_on_bus_master(gremlin, true).ok();
            hardware.allow_arbitration(gremlin, false).ok();
            hardware.reset(gremlin).ok();
            hardware.start_sleep(gremlin, [5, 6]).ok();
            hardware.has_woken(gremlin).ok();
            hardware.clear_wake(gremlin).ok();
            hardware.disable(gremlin).ok();
        });
    }
}
