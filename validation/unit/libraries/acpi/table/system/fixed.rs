// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the fixed description table in every size that firmware uses.

use acpi::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use acpi::foundation::error::Error;
use acpi::foundation::text::FixedText;
use acpi::table::system::fixed::{
    ArmBootFeatures, BootFeatures, CachePersistence, ExtendedBlocks, FixedDescription,
    FixedFeatures, PowerProfile,
};
use acpi::table::system::header::Table;

use crate::{assert_table, codes, encode, positions, refuse, register, seal, wire};

const EVERY_FEATURE: u32 = 0x00FF_FFFF;

fn port(width: u8, address: u64) -> GenericAddress {
    GenericAddress {
        space: AddressSpace::SystemPort,
        width,
        offset: 0,
        access: AccessSize::Undefined,
        address,
    }
}

fn description() -> FixedDescription {
    FixedDescription {
        control_structure: 1,
        definition_block: 2,
        interrupt_model: 1,
        profile: PowerProfile::Tablet,
        interrupt: 9,
        command_port: 0xB2,
        enable_command: 3,
        disable_command: 4,
        hibernate_command: 5,
        performance_command: 6,
        first_event_block: 0x400,
        second_event_block: 0x410,
        first_control_block: 0x404,
        second_control_block: 0x414,
        auxiliary_control_block: 0x450,
        timer_block: 0x408,
        first_general_block: 0x420,
        second_general_block: 0x430,
        event_length: 4,
        control_length: 2,
        auxiliary_control_length: 1,
        timer_length: 4,
        first_general_length: 16,
        second_general_length: 8,
        second_general_base: 64,
        idle_command: 7,
        second_idle_latency: 100,
        third_idle_latency: 1000,
        flush_size: 1024,
        flush_stride: 16,
        duty_offset: 1,
        duty_width: 3,
        day_alarm: 0x0D,
        month_alarm: 0x0E,
        century: 0x32,
        boot: BootFeatures {
            has_legacy_devices: true,
            lacks_real_time_clock: true,
            ..BootFeatures::default()
        },
        features: FixedFeatures {
            has_cache_invalidation: true,
            is_hardware_reduced: true,
            has_efficient_idle: true,
            cache_persistence: CachePersistence::Persistent,
            ..FixedFeatures::default()
        },
        ..FixedDescription::default()
    }
}

fn encoded_description() -> Vec<u8> {
    wire![
        1_u32,
        2_u32,
        [1_u8, 8],
        9_u16,
        0xB2_u32,
        [3_u8, 4, 5, 6],
        0x400_u32,
        0x410_u32,
        0x404_u32,
        0x414_u32,
        0x450_u32,
        0x408_u32,
        0x420_u32,
        0x430_u32,
        [4_u8, 2, 1, 4, 16, 8, 64, 7],
        100_u16,
        1000_u16,
        1024_u16,
        16_u16,
        [1_u8, 3, 0x0D, 0x0E, 0x32],
        0x21_u16,
        0_u8,
        0x00B0_0001_u32,
    ]
}

fn blocks() -> ExtendedBlocks {
    ExtendedBlocks {
        control_structure: 0x1_0000_0001,
        definition_block: 0x1_0000_0002,
        first_event: port(32, 0x400),
        second_event: port(32, 0x410),
        first_control: port(16, 0x404),
        second_control: port(16, 0x414),
        auxiliary_control: port(8, 0x450),
        timer: port(32, 0x408),
        first_general: port(128, 0x420),
        second_general: port(64, 0x430),
    }
}

#[test]
fn every_historic_length_is_understood() {
    let first = description();
    let second = FixedDescription {
        reset_register: Some(port(8, 0xCF9)),
        reset_value: Some(6),
        ..first
    };
    let fourth = FixedDescription {
        arm_boot: Some(ArmBootFeatures {
            has_power_coordination: true,
            coordinates_through_hypervisor: true,
        }),
        minor_revision: Some(5),
        ..second
    };
    let extended = FixedDescription {
        extended: Some(blocks()),
        ..fourth
    };
    let fifth = FixedDescription {
        sleep_control: Some(port(8, 0x500)),
        sleep_status: Some(port(8, 0x501)),
        ..extended
    };
    let sixth = FixedDescription {
        hypervisor: Some(FixedText::new(*b"HOSTHOST")),
        ..fifth
    };
    let mut content = encoded_description();
    let expectations = [
        (first, 116, Vec::new()),
        (second, 129, wire![register(1, 8, 0, 0, 0xCF9), 6_u8]),
        (fourth, 132, wire![3_u16, 5_u8]),
        (
            extended,
            244,
            wire![
                0x1_0000_0001_u64,
                0x1_0000_0002_u64,
                register(1, 32, 0, 0, 0x400),
                register(1, 32, 0, 0, 0x410),
                register(1, 16, 0, 0, 0x404),
                register(1, 16, 0, 0, 0x414),
                register(1, 8, 0, 0, 0x450),
                register(1, 32, 0, 0, 0x408),
                register(1, 128, 0, 0, 0x420),
                register(1, 64, 0, 0, 0x430),
            ],
        ),
        (
            fifth,
            268,
            wire![register(1, 8, 0, 0, 0x500), register(1, 8, 0, 0, 0x501)],
        ),
        (sixth, 276, wire![b"HOSTHOST"]),
    ];
    for (expected, length, addition) in expectations {
        content.extend(addition);
        let bytes = seal(*b"FACP", 6, &content);
        assert_eq!(bytes.len(), length);
        assert_table(&expected, &bytes);
    }
}

#[test]
fn later_fields_need_the_earlier_ones() {
    let description = FixedDescription {
        reset_value: Some(6),
        ..description()
    };
    assert_eq!(refuse(&description), Error::ValueOutOfRange);
}

#[test]
fn wide_addresses_win_unless_they_are_zero() {
    let narrow = description();
    assert_eq!(narrow.control_structure_address(), 1);
    assert_eq!(narrow.definition_block_address(), 2);
    let wide = FixedDescription {
        extended: Some(blocks()),
        ..narrow
    };
    assert_eq!(wide.control_structure_address(), 0x1_0000_0001);
    assert_eq!(wide.definition_block_address(), 0x1_0000_0002);
    let empty = FixedDescription {
        extended: Some(ExtendedBlocks::default()),
        ..narrow
    };
    assert_eq!(empty.control_structure_address(), 1);
    assert_eq!(empty.definition_block_address(), 2);
}

#[test]
fn the_first_tables_say_nothing_in_later_fields() {
    let first = FixedDescription {
        features: FixedFeatures::from_bits(EVERY_FEATURE),
        ..description()
    };
    let second = FixedDescription {
        reset_register: Some(port(8, 0xCF9)),
        reset_value: Some(6),
        ..first
    };
    let last = FixedDescription {
        arm_boot: Some(ArmBootFeatures::from_bits(3)),
        minor_revision: Some(5),
        ..second
    };
    for description in [first, second, last] {
        let mut expected = seal(*b"FACP", 1, &encode(&description));
        for reserved in [45, 55, 95, 110] {
            expected[reserved] = 0;
        }
        expected[109] = 0b11;
        expected[114] &= !(1 << 4);
        assert_eq!(encode(&description.effective()), expected[36..]);
    }
}

#[test]
fn reduced_hardware_has_no_use_for_the_classic_fields() {
    let reduced = FixedDescription {
        features: FixedFeatures::from_bits(EVERY_FEATURE),
        reset_register: Some(port(8, 0xCF9)),
        reset_value: Some(6),
        arm_boot: Some(ArmBootFeatures::from_bits(3)),
        minor_revision: Some(5),
        extended: Some(blocks()),
        sleep_control: Some(port(8, 0x500)),
        sleep_status: Some(port(8, 0x501)),
        hypervisor: Some(FixedText::new(*b"HOSTHOST")),
        ..description()
    };
    let mut expected = seal(*b"FACP", 6, &encode(&reduced));
    let mut features = EVERY_FEATURE;
    for ignored in [1, 2, 3, 7, 8, 13, 14, 16, 17] {
        features &= !(1 << ignored);
    }
    expected[46..=108].fill(0);
    expected[96..=99].fill(0xFF);
    expected[112..=115].copy_from_slice(&features.to_le_bytes());
    expected[148..=243].fill(0);
    assert_eq!(encode(&reduced.effective()), expected[36..]);
    let classic = FixedDescription {
        features: FixedFeatures {
            is_hardware_reduced: false,
            ..reduced.features
        },
        ..reduced
    };
    assert_eq!(classic.effective(), classic);
}

#[test]
fn a_table_that_ends_inside_a_field_is_refused() {
    let mut content = encoded_description();
    content.extend(register(1, 8, 0, 0, 0xCF9));
    for length in content.len() - 11..content.len() {
        let bytes = seal(*b"FACP", 2, &content[..length]);
        let outcome = Table::<FixedDescription>::parse(&bytes);
        assert!(
            matches!(outcome, Err(Error::UnexpectedEnd { .. })),
            "{length}"
        );
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        PowerProfile: u8 {
            Unspecified = 0,
            Desktop = 1,
            Mobile = 2,
            Workstation = 3,
            EnterpriseServer = 4,
            SmallOfficeServer = 5,
            Appliance = 6,
            PerformanceServer = 7,
            Tablet = 8,
        }
        CachePersistence: u8 {
            Unreported = 0,
            Volatile = 1,
            Persistent = 2,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        BootFeatures {
            has_legacy_devices = 0,
            has_keyboard_controller = 1,
            lacks_video_graphics_array = 2,
            lacks_message_signaled_interrupts = 3,
            forbids_link_power_management = 4,
            lacks_real_time_clock = 5,
        }
        FixedFeatures {
            has_cache_invalidation = 0,
            has_cache_flush = 1,
            has_first_idle_state = 2,
            has_multiprocessor_second_idle_state = 3,
            lacks_power_button = 4,
            lacks_sleep_button = 5,
            lacks_clock_status = 6,
            clock_wakes_from_hibernation = 7,
            has_wide_timer = 8,
            is_dockable = 9,
            has_reset_register = 10,
            is_sealed = 11,
            is_headless = 12,
            needs_sleep_instruction = 13,
            has_express_wake = 14,
            prefers_platform_clock = 15,
            keeps_clock_status = 16,
            has_remote_power_on = 17,
            needs_cluster_routing = 18,
            needs_physical_routing = 19,
            is_hardware_reduced = 20,
            has_efficient_idle = 21,
            cache_persistence = 22..=23,
        }
    }
}
