// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the three watchdog tables.

use acpi::foundation::address::{AddressSpace, GenericAddress};
use acpi::foundation::list::List;
use acpi::table::diagnosis::watchdog::{
    CountUnit, WatchdogAction, WatchdogActions, WatchdogCapability, WatchdogDescription,
    WatchdogFlags, WatchdogInstruction, WatchdogOperation, WatchdogResources, WatchdogStatus,
    WatchdogStep,
};

use crate::{assert_table, codes, positions, register, seal, wire};

const REGISTER: GenericAddress = GenericAddress {
    space: AddressSpace::SystemPort,
    width: 16,
    address: 0x460,
    ..GenericAddress::ABSENT
};

#[test]
fn actions_describe_a_device_and_its_steps() {
    let steps = [WatchdogStep {
        action: WatchdogAction::SetRunning,
        instruction: WatchdogInstruction {
            operation: WatchdogOperation::WriteCountdown,
            is_register_preserved: true,
        },
        register: REGISTER,
        value: 1,
        mask: 0x3FF,
    }];
    let expected = WatchdogActions {
        period_milliseconds: 600,
        maximum_count: 0x3FF,
        minimum_count: 2,
        flags: WatchdogFlags {
            is_enabled: true,
            stops_in_sleep: true,
        },
        steps: List::new(&steps),
        ..WatchdogActions::default()
    };
    let content = wire![
        32_u32,
        0xFFFF_u16,
        [0xFF_u8, 0xFF, 0xFF, 0, 0, 0],
        600_u32,
        0x3FF_u32,
        2_u32,
        [0x81_u8, 0, 0, 0],
        1_u32,
        [9_u8, 0x83, 0, 0],
        register(1, 16, 0, 0, 0x460),
        1_u32,
        0x3FF_u32,
    ];
    assert_table(&expected, &seal(*b"WDAT", 1, &content));
}

#[test]
fn descriptions_report_the_last_reset() {
    let expected = WatchdogDescription {
        specification_version: 0x0100,
        table_version: 0x0101,
        vendor: 0x8086,
        register: REGISTER,
        maximum_count: 0x3FF,
        minimum_count: 4,
        period_milliseconds: 600,
        status: WatchdogStatus {
            is_available: true,
            was_reset_by_watchdog: true,
            ..WatchdogStatus::default()
        },
        capability: WatchdogCapability {
            resets_automatically: true,
            supports_alerts: true,
        },
    };
    let content = wire![
        0x0100_u16,
        0x0101_u16,
        0x8086_u16,
        register(1, 16, 0, 0, 0x460),
        0x3FF_u16,
        4_u16,
        600_u16,
        0x1001_u16,
        3_u16,
    ];
    assert_table(&expected, &seal(*b"WDDT", 1, &content));
}

#[test]
fn resources_locate_the_registers() {
    let expected = WatchdogResources {
        control_register: REGISTER,
        count_register: GenericAddress::ABSENT,
        device_identifier: 1,
        vendor_identifier: 2,
        bus: 3,
        device: 4,
        function: 5,
        segment: 6,
        maximum_count: 511,
        unit: CountUnit::TenMilliseconds,
    };
    let content = wire![
        register(1, 16, 0, 0, 0x460),
        register(0, 0, 0, 0, 0),
        1_u16,
        2_u16,
        [3_u8, 4, 5, 6],
        511_u16,
        2_u8,
    ];
    assert_table(&expected, &seal(*b"WDRT", 1, &content));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        WatchdogAction: u8 {
            Reset = 1,
            QueryCurrentCountdown = 4,
            QueryCountdown = 5,
            SetCountdown = 6,
            QueryRunning = 8,
            SetRunning = 9,
            QueryStopped = 10,
            SetStopped = 11,
            QueryReboot = 16,
            SetReboot = 17,
            QueryShutdown = 18,
            SetShutdown = 19,
            QueryStatus = 32,
            SetStatus = 33,
        }
        WatchdogOperation: u8 {
            ReadValue = 0,
            ReadCountdown = 1,
            WriteValue = 2,
            WriteCountdown = 3,
        }
        CountUnit: u8 {
            Second = 0,
            HundredMilliseconds = 1,
            TenMilliseconds = 2,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        WatchdogStatus {
            is_available = 0,
            is_active = 1,
            is_owned_by_system = 2,
            was_reset_by_user = 11,
            was_reset_by_watchdog = 12,
            has_lost_power = 13,
            was_reset_by_unknown = 14,
        }
    }
}
