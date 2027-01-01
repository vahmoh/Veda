// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of host bridges: bus numbers, windows and every kind of plug record.

use acpi::bytecode::assembly::Package;
use acpi::device::Device;
use acpi::device::configuration::bridge::{
    BridgeRegisters, ConventionalRecord, ConventionalSettings, DeviceKinds, ExpressRecord,
    FunctionKinds, PlugRecord, RegisterLocation, RegisterRecord, RegisterSetting, RegisterUpdate,
    SplitRecord,
};
use acpi::machine::object::Object;
use acpi::machine::sequence::{Rows, Sequence};

use crate::{Laboratory, answers, codes, declares, device, locate, name, positions};

const SETTINGS: ConventionalSettings = ConventionalSettings {
    cache_line_size: 16,
    latency_timer: 64,
    reports_system_errors: true,
    reports_parity_errors: false,
};

const CONVENTIONAL: PlugRecord<'_> =
    PlugRecord::Conventional(ConventionalRecord { settings: SETTINGS });

const SPLIT: PlugRecord<'_> = PlugRecord::Split(SplitRecord {
    maximum_read_byte_count: 1,
    average_split_transactions: 2,
    total_split_transactions: 3,
});

const UPDATE: RegisterUpdate = RegisterUpdate {
    mask: 0xFFFF_FFF0,
    value: 0x05,
};

const EXPRESS: PlugRecord<'_> = PlugRecord::Express(ExpressRecord {
    uncorrectable_error_mask: UPDATE,
    uncorrectable_error_severity: UPDATE,
    correctable_error_mask: UPDATE,
    error_capabilities: UPDATE,
    device_control: UPDATE,
    link_control: UPDATE,
    secondary_error_severity: UPDATE,
    secondary_error_mask: UPDATE,
});

fn setting() -> RegisterSetting {
    RegisterSetting {
        devices: DeviceKinds {
            has_root_ports: true,
            ..DeviceKinds::default()
        },
        functions: FunctionKinds {
            has_plain_functions: true,
            ..FunctionKinds::default()
        },
        location: RegisterLocation::ExtendedCapability,
        capability: 1,
        capability_version: 2,
        vendor: 3,
        vendor_capability: 4,
        vendor_capability_revision: 5,
        match_offset: 6,
        match_mask: 7,
        match_value: 8,
        offset: 9,
        update: UPDATE,
    }
}

#[test]
fn bridges_know_their_buses() {
    let registers = BridgeRegisters {
        version: 1,
        address: 0x40_0000_0000,
        length: 0x1_0000,
    };
    answers! {
        Device,
        (
            name("_SEG", 1_u8),
            name("_BBN", 0x80_u8),
            name("_CBA", 0xE000_0000_u32),
            name("_CBR", registers),
            name("_HPP", SETTINGS),
        ),
        segment_group() => 1,
        base_bus() => 0x80,
        configuration_base() => 0xE000_0000,
        bridge_registers() => registers,
        plug_settings() => SETTINGS,
    }
}

#[test]
fn plug_records_come_in_four_kinds() {
    let settings = [setting(), setting()];
    let registers = PlugRecord::Registers(RegisterRecord {
        settings: Rows::new(&settings),
    });
    let foreign = [9, 1].map(Object::from);
    let foreign = PlugRecord::Unknown(Object::from(foreign.as_slice()));
    let records = [CONVENTIONAL, SPLIT, EXPRESS, registers, foreign];
    answers! {
        Device, name("_HPX", Sequence::new(&records)),
        plug_records() => Sequence::new(&records),
    }
    answers! {
        Device, name("_HPX", Package((0_u8, 1_u8, 16_u8, 64_u8, 1_u8, 0_u8))),
        plug_records() => Sequence::new(&[CONVENTIONAL]),
    }
    let update = (0xFFFF_FFF0_u32, 5_u8);
    let updates = (update, update, update, update);
    let setting = (0x10_u8, 1_u8, 2_u8, [1_u8, 2, 3, 4, 5, 6, 7, 8, 9], update);
    declares! {
        PlugRecord<'_>: CONVENTIONAL => Package((0_u8, 1_u8, 16_u8, 64_u8, 1_u8, 0_u8)),
        PlugRecord<'_>: SPLIT => Package((1_u8, 1_u8, 1_u8, 2_u8, 3_u8)),
        PlugRecord<'_>: EXPRESS => Package((2_u8, 1_u8, updates, updates)),
        PlugRecord<'_>: registers => Package((3_u8, 1_u8, 2_u8, setting, setting)),
    }
    assert_eq!(UPDATE.apply(0x1234_567F), 0x1234_5675);
}

#[test]
fn settings_reach_devices_below() {
    let terms = device("DEV0", (name("_HPP", SETTINGS), device("DEV2", ())));
    let mut laboratory = Laboratory::new(terms);
    let (mut machine, host) = laboratory.boot();
    let below = Device::new(locate(&machine, "DEV0.DEV2"));
    assert_eq!(below.plug_settings(&mut machine, host), Ok(Some(SETTINGS)));
    assert_eq!(below.plug_records(&mut machine, host), Ok(None));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        RegisterLocation: u8 {
            Configuration = 0,
            Capability = 1,
            ExtendedCapability = 2,
            VendorCapability = 3,
            DesignatedVendorCapability = 4,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        DeviceKinds {
            has_endpoints = 0,
            has_legacy_endpoints = 1,
            has_integrated_endpoints = 2,
            has_event_collectors = 3,
            has_root_ports = 4,
            has_upstream_ports = 5,
            has_downstream_ports = 6,
            has_conventional_bridges = 7,
            has_express_bridges = 8,
        }
        FunctionKinds {
            has_plain_functions = 0,
            has_physical_functions = 1,
            has_virtual_functions = 2,
        }
    }
}
