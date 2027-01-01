// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of display adapters: policy, outputs, startup choice and the image read in parts.

use acpi::Error;
use acpi::bytecode::assembly::{Buffer, Package, Term};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::device::display::adapter::{
    DisplayAdapter, StartupDevice, StartupOptions, StartupOutcome, SwitchingMode, SwitchingPolicy,
};
use acpi::device::display::output::{OutputIdentifier, OutputKind};
use acpi::machine::sequence::Sequence;

use crate::{
    Laboratory, answers, codes, give, locate, method, name, path, positions, recording, used_memory,
};

const PANEL: OutputIdentifier = OutputIdentifier {
    index: 0,
    port: 1,
    kind: OutputKind::InternalPanel,
    vendor_specific: 0,
    is_detected_by_firmware: true,
    is_not_analog: false,
    pipe: 0,
    follows_standard: true,
};

#[test]
fn adapters_switch_outputs() {
    let monitor = OutputIdentifier {
        port: 0,
        kind: OutputKind::Analog,
        pipe: 5,
        ..PANEL
    };
    answers! {
        DisplayAdapter,
        (
            recording("_DOS", 1, 0_u8),
            name("_DOD", Package((0x8001_0410_u32, 0x8015_0100_u32))),
            recording("_ROM", 2, Buffer(&[0x55, 0xAA])),
            name("_GPD", 3_u8),
            recording("_SPD", 1, 1_u8),
            name("_VPO", 0x0D_u8),
        ),
        set_switching_policy(SwitchingPolicy {
            mode: SwitchingMode::FirmwareSwitches,
            keeps_brightness: true,
        }) => (); "0x5",
        outputs() => Sequence::new(&[PANEL, monitor]),
        image(0x1000, 16) => [0x55, 0xAA].as_slice(); "0x1000, 0x10",
        startup_device() => StartupDevice::Express,
        set_startup_device(StartupDevice::PeripheralBus) => StartupOutcome::Failure; "0x1",
        startup_options() => StartupOptions {
            has_mainboard: true,
            has_peripheral_bus: false,
            has_graphics_port: true,
            has_express: true,
        },
    }
}

fn copy(objects: &impl Term, memory: &mut [u8]) -> Result<usize, Error> {
    let mut laboratory = Laboratory::with_device(objects);
    let (mut machine, host) = laboratory.boot();
    let adapter = DisplayAdapter::new(locate(&machine, "DEV0"));
    adapter.copy_image(&mut machine, host, memory)
}

fn image() -> Vec<u8> {
    (0..10_000_u16)
        .map(|position| position.to_le_bytes()[0] ^ 0xA5)
        .collect()
}

fn supply(content: &[u8]) -> impl Term {
    let source = path("\\DEV0.IMAG");
    let part = (source, Token::Argument(0), Token::Argument(1), ());
    let is_greedy = Operation::LogicalGreater.of((Token::Argument(1), 4096_u64));
    let refusal = Operation::If.of((is_greedy, give(Buffer(&[]))));
    (
        name("IMAG", Buffer(content)),
        method("_ROM", 2, (refusal, give(Operation::Middle.of(part)))),
    )
}

#[test]
fn images_are_copied_in_parts() {
    let image = image();
    let mut memory = used_memory(12_000);
    assert_eq!(copy(&supply(&image), &mut memory), Ok(10_000));
    assert_eq!(memory[..10_000], image);
    let mut memory = used_memory(8192);
    assert_eq!(copy(&supply(&image), &mut memory), Ok(8192));
    assert_eq!(memory, image[..8192]);
    let mut memory = used_memory(5000);
    assert_eq!(copy(&supply(&image), &mut memory), Ok(5000));
    assert_eq!(memory, image[..5000]);
    assert_eq!(copy(&supply(&image), &mut []), Ok(0));
    assert_eq!(copy(&(), &mut memory), Ok(0));
}

#[test]
fn careless_images_cannot_overflow() {
    let generous = method("_ROM", 2, give(Buffer(&[7; 100])));
    let mut memory = [0; 40];
    assert_eq!(copy(&generous, &mut memory), Ok(40));
    assert_eq!(memory, [7; 40]);
    let mut memory = [0; 200];
    assert_eq!(copy(&generous, &mut memory), Ok(100));
    let wrong = method("_ROM", 2, give(1_u8));
    assert_eq!(copy(&wrong, &mut memory), Err(Error::UnexpectedType));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        SwitchingMode: u8 {
            SystemSwitches = 0,
            FirmwareSwitches = 1,
            Locked = 2,
            SystemSwitchesEvents = 3,
        }
        StartupDevice: u32 {
            Mainboard = 0,
            PeripheralBus = 1,
            GraphicsPort = 2,
            Express = 3,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        SwitchingPolicy {
            mode = 0..=1,
            keeps_brightness = 2,
        }
        StartupOptions {
            has_mainboard = 0,
            has_peripheral_bus = 1,
            has_graphics_port = 2,
            has_express = 3,
        }
    }
}
