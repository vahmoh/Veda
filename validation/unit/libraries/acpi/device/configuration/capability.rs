// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of negotiations: the exact arguments, masked answers and every defined capability word.

use acpi::Error;
use acpi::bytecode::assembly::Buffer;
use acpi::bytecode::token::Token;
use acpi::device::Device;
use acpi::device::configuration::capability::{
    CapabilityInterface, ComputeLinkControl, ComputeLinkSupport, NegotiationFlags,
    PeripheralBusControl, PeripheralBusSupport, PlatformSupport, SerialBusTunnels,
};

use crate::{Laboratory, locate, name, positions, recorded, recording};

fn negotiate(
    answer: impl acpi::bytecode::assembly::Term,
    capabilities: &mut [u32],
) -> (acpi::Result<Option<NegotiationFlags>>, String) {
    let mut laboratory = Laboratory::with_device(&recording("_OSC", 4, answer));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let interface = CapabilityInterface::PLATFORM;
    let outcome = device.negotiate(&mut machine, host, &interface, capabilities, true);
    let recorded = recorded(&machine);
    (outcome, recorded)
}

#[test]
fn every_interface_has_its_identifier() {
    for (interface, identifier) in [
        (
            CapabilityInterface::PLATFORM,
            "0811b06e-4a27-44f9-8d60-3cbbc22e7b48",
        ),
        (
            CapabilityInterface::PERIPHERAL_BUS,
            "33db4d5b-1ff7-401c-9657-7441c03dd766",
        ),
        (
            CapabilityInterface::COMPUTE_LINK,
            "68f2d50b-c469-4d8a-bd3d-941a103fd3fc",
        ),
        (
            CapabilityInterface::SERIAL_BUS,
            "23a0d13a-26ab-486c-9c5f-0ffa525a575a",
        ),
    ] {
        assert_eq!(interface.identifier.to_string(), identifier);
        assert_eq!(interface.revision, 1);
    }
}

#[test]
fn negotiations_pass_four_arguments() {
    let mut capabilities = [0x1122_3344];
    let (outcome, recorded) = negotiate(Token::Argument(3), &mut capabilities);
    let echo = NegotiationFlags {
        is_query: true,
        ..NegotiationFlags::default()
    };
    assert_eq!(outcome, Ok(Some(echo)));
    assert_eq!(capabilities, [0x1122_3344]);
    assert_eq!(
        recorded,
        "Buffer([6E, B0, 11, 08, 27, 4A, F9, 44, 8D, 60, 3C, BB, C2, 2E, 7B, 48]), 0x1, 0x2, \
         Buffer([01, 00, 00, 00, 44, 33, 22, 11])"
    );
}

#[test]
fn answers_replace_the_capabilities() {
    let mut capabilities = [0xFFFF_FFFF, 0xFFFF_FFFF];
    let answer = Buffer(&[0x10, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]);
    let (outcome, _) = negotiate(answer, &mut capabilities);
    let masked = NegotiationFlags {
        has_masked_capabilities: true,
        ..NegotiationFlags::default()
    };
    assert_eq!(outcome, Ok(Some(masked)));
    assert_eq!(capabilities, [1, 2]);
}

#[test]
fn unusable_answers_are_refused() {
    let mut capabilities = [7, 8];
    for length in 0..12 {
        let (outcome, _) = negotiate(Buffer(&vec![1; length]), &mut capabilities);
        assert_eq!(outcome, Err(Error::UnexpectedEnd { position: 0 }));
        assert_eq!(capabilities, [7, 8]);
    }
    assert_eq!(negotiate(1_u8, &mut [0]).0, Err(Error::UnexpectedType));
    assert_eq!(
        negotiate(1_u8, &mut [0; 16]).0,
        Err(Error::InsufficientSpace)
    );
    let mut laboratory = Laboratory::with_device(&name("_HID", 0_u8));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let interface = CapabilityInterface::SERIAL_BUS;
    let absent = device.negotiate(&mut machine, host, &interface, &mut [0], false);
    assert_eq!(absent, Ok(None));
}

#[test]
fn capability_words_have_the_defined_bits() {
    let platform = PlatformSupport {
        has_error_interface: true,
        has_native_serial_bus_4: true,
        has_fixed_hardware_regions: true,
        ..PlatformSupport::default()
    };
    assert_eq!(platform.to_bits(), Ok(0x0044_0010));
    let support = PeripheralBusSupport {
        has_message_interrupts: true,
        has_register_plug_records: true,
        ..PeripheralBusSupport::default()
    };
    assert_eq!(support.to_bits(), Ok(0x0110));
    let control = PeripheralBusControl {
        native_plug: true,
        downstream_port_containment: true,
        ..PeripheralBusControl::default()
    };
    assert_eq!(control.to_bits(), Ok(0x81));
    let link = ComputeLinkSupport {
        has_native_plug: true,
        ..ComputeLinkSupport::default()
    };
    assert_eq!(link.to_bits(), Ok(0x08));
    let link = ComputeLinkControl {
        memory_error_reporting: true,
    };
    assert_eq!(link.to_bits(), Ok(0x01));
    let tunnels = SerialBusTunnels {
        carries_express: true,
        ..SerialBusTunnels::default()
    };
    assert_eq!(tunnels.to_bits(), Ok(0x04));
}

#[test]
fn every_field_has_its_place() {
    positions! {
        NegotiationFlags {
            is_query = 0,
            has_failed = 1,
            has_unrecognized_interface = 2,
            has_unrecognized_revision = 3,
            has_masked_capabilities = 4,
        }
        PlatformSupport {
            has_processor_aggregator = 0,
            has_performance_limit_reports = 1,
            has_hot_power_resources = 2,
            has_plug_reports = 3,
            has_error_interface = 4,
            has_continuous_performance = 5,
            has_continuous_performance_2 = 6,
            has_platform_coordinated_idle = 7,
            has_system_initiated_idle = 8,
            has_fast_thermal_sampling = 9,
            has_many_performance_states = 10,
            has_generic_events = 11,
            has_diverse_highest_performance = 12,
            has_interrupt_sources = 13,
            has_flexible_performance_registers = 14,
            has_assisted_error_sources = 15,
            has_several_performance_channels = 16,
            has_generic_initiators = 17,
            has_native_serial_bus_4 = 18,
            has_charge_limiting = 19,
            has_runtime_mechanism = 21,
            has_fixed_hardware_regions = 22,
        }
        PeripheralBusSupport {
            has_extended_configuration = 0,
            has_active_state_power_management = 1,
            has_clock_power_management = 2,
            has_segment_groups = 3,
            has_message_interrupts = 4,
            has_disconnect_recovery = 7,
            has_register_plug_records = 8,
        }
        PeripheralBusControl {
            native_plug = 0,
            standard_plug = 1,
            power_management_events = 2,
            advanced_error_reporting = 3,
            capability_structures = 4,
            latency_tolerance = 5,
            downstream_port_containment = 7,
        }
        ComputeLinkSupport {
            has_first_port_registers = 0,
            has_second_port_registers = 1,
            has_protocol_error_reporting = 2,
            has_native_plug = 3,
        }
        SerialBusTunnels {
            carries_serial_bus_3 = 0,
            carries_display_port = 1,
            carries_express = 2,
            connects_domains = 3,
        }
    }
}
