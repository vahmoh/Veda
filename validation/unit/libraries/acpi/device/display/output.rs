// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of display outputs: brightness, identification, states and the bits of every identifier.

use acpi::bytecode::assembly::{Buffer, Package};
use acpi::device::display::output::{
    BrightnessLevels, DesiredOutput, DisplayNotification, DisplayOutput, OutputIdentifier,
    OutputKind, OutputState, OutputStatus,
};
use acpi::machine::sequence::Sequence;

use crate::{answers, codes, declares, name, positions, recording};

const LEVELS: BrightnessLevels<'_> = BrightnessLevels {
    on_line_power: 100,
    on_battery: 50,
    levels: Sequence::new(&[0, 25, 50, 100]),
};

#[test]
fn outputs_have_brightness_and_states() {
    answers! {
        DisplayOutput,
        (
            name("_BCL", Package((100_u8, 50_u8, 0_u8, 25_u8, 50_u8, 100_u8))),
            recording("_BCM", 1, 0_u8),
            name("_BQC", 25_u8),
            recording("_DDC", 1, Buffer(&[0; 128])),
            name("_DCS", 0x1F_u8),
            name("_DGS", 1_u8),
            recording("_DSS", 1, 0_u8),
        ),
        brightness_levels() => LEVELS,
        set_brightness(75) => (); "0x4B",
        brightness() => 25,
        identification(1) => Some([0; 128].as_slice()); "0x1",
        status() => OutputStatus {
            exists: true,
            is_active: true,
            is_ready: true,
            is_functioning: true,
            is_attached: true,
        },
        desired_state() => DesiredOutput::Active,
        set_state(OutputState {
            is_active: true,
            is_deferred: false,
            is_final: true,
        }) => (); "0x80000001",
    }
    answers! {
        DisplayOutput, name("_DDC", 0_u8),
        identification(2) => None,
    }
    declares! {
        BrightnessLevels<'_>: LEVELS,
    }
}

#[test]
fn identifiers_name_ports_and_kinds() {
    let identifier = OutputIdentifier {
        index: 1,
        port: 2,
        kind: OutputKind::ExternalDigital,
        vendor_specific: 4,
        is_detected_by_firmware: false,
        is_not_analog: true,
        pipe: 6,
        follows_standard: true,
    };
    assert_eq!(identifier.to_bits(), Ok(0x801A_4321));
    assert_eq!(OutputIdentifier::from_bits(0x801A_4321), identifier);
}

#[test]
fn hotkeys_have_their_own_notifications() {
    for (value, notification) in [
        (0x80, DisplayNotification::OutputSwitchRequest),
        (0x81, DisplayNotification::OutputStatusChange),
        (0x82, DisplayNotification::CycleOutput),
        (0x83, DisplayNotification::NextOutput),
        (0x84, DisplayNotification::PreviousOutput),
        (0x85, DisplayNotification::CycleBrightness),
        (0x86, DisplayNotification::IncreaseBrightness),
        (0x87, DisplayNotification::DecreaseBrightness),
        (0x88, DisplayNotification::ZeroBrightness),
        (0x89, DisplayNotification::DisplayOff),
    ] {
        assert_eq!(DisplayNotification::from(value), notification);
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        OutputKind: u8 {
            Other = 0,
            Analog = 1,
            Television = 2,
            ExternalDigital = 3,
            InternalPanel = 4,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        OutputIdentifier {
            index = 0..=3,
            port = 4..=7,
            kind = 8..=11,
            vendor_specific = 12..=15,
            is_detected_by_firmware = 16,
            is_not_analog = 17,
            pipe = 18..=20,
            follows_standard = 31,
        }
        OutputStatus {
            exists = 0,
            is_active = 1,
            is_ready = 2,
            is_functioning = 3,
            is_attached = 4,
        }
        OutputState {
            is_active = 0,
            is_deferred = 30,
            is_final = 31,
        }
    }
}
