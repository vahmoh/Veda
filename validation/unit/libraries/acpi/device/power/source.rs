// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of power sources: line power, information, redundancy and the consumers of a source.

use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::power::battery::ThresholdOutcome;
use acpi::device::power::source::{
    PowerSource, PowerSourceInformation, PowerSourceNotification, PowerSourceState,
    PowerSourceStatus,
};
use acpi::foundation::text::Text;
use acpi::machine::sequence::Sequence;

use crate::{answers, codes, declares, name, path, positions, recording};

const INFORMATION: PowerSourceInformation<'_> = PowerSourceInformation {
    state: PowerSourceState {
        is_redundant: true,
        is_shared: false,
    },
    maximum_output_milliwatts: Some(65_000),
    maximum_input_milliwatts: None,
    model: Text::new(b"ADAPTER"),
    serial_number: Text::new(b"1"),
    manufacturer: Text::new(b"MAKER"),
};

#[test]
fn sources_supply_consumers() {
    let path = path("\\DEV1");
    let status = PowerSourceStatus {
        output_milliwatts: Some(20_000),
    };
    answers! {
        PowerSource,
        (
            name("_PSR", 1_u8),
            name("_PIF", INFORMATION),
            name("_PRL", Package((path,))),
            name("_PCS", status),
            recording("_PST", 3, 4_u8),
        ),
        |other|
        is_online() => true,
        information() => INFORMATION,
        redundant_sources() => Sequence::new(&[other]),
        status() => status,
        set_output_threshold(2, 45_000) => ThresholdOutcome::UnsupportedKind; "0x1, 0x2, 0xAFC8",
    }
    answers! {
        Device, name("_PCL", Package((path,))), |other|
        power_consumers() => Sequence::new(&[other]),
    }
    declares! {
        PowerSourceInformation<'_>: INFORMATION,
        PowerSourceStatus: status => Package([1_u32, 0, 20_000]),
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        PowerSourceNotification: u64 {
            StatusChange = 0x80,
            InformationChange = 0x81,
            OutputChange = 0x83,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        PowerSourceState {
            is_redundant = 0,
            is_shared = 1,
        }
    }
}
