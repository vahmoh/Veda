// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Capabilities: system and firmware negotiate who supports and who controls a feature.

use crate::foundation::bits::bits;
use crate::foundation::error::Result;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::name::Segment;
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;
use crate::machine::host::Host;
use crate::machine::object::Object;
use crate::machine::query::Device;
use crate::machine::state::Machine;

const NEGOTIATE: Segment = Segment::literal(*b"_OSC");
const LONGEST: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapabilityInterface {
    pub identifier: UniversallyUniqueIdentifier,
    pub revision: u32,
}

impl CapabilityInterface {
    pub const PLATFORM: Self = Self::first(0x0811_B06E_4A27_44F9_8D60_3CBB_C22E_7B48);
    pub const PERIPHERAL_BUS: Self = Self::first(0x33DB_4D5B_1FF7_401C_9657_7441_C03D_D766);
    pub const COMPUTE_LINK: Self = Self::first(0x68F2_D50B_C469_4D8A_BD3D_941A_103F_D3FC);
    pub const SERIAL_BUS: Self = Self::first(0x23A0_D13A_26AB_486C_9C5F_0FFA_525A_575A);

    const fn first(identifier: u128) -> Self {
        Self {
            identifier: UniversallyUniqueIdentifier::new(identifier),
            revision: 1,
        }
    }
}

bits! {
    pub struct NegotiationFlags: u32 {
        is_query: bool = 0,
        has_failed: bool = 1,
        has_unrecognized_interface: bool = 2,
        has_unrecognized_revision: bool = 3,
        has_masked_capabilities: bool = 4,
    }
}

bits! {
    pub struct PlatformSupport: u32 {
        has_processor_aggregator: bool = 0,
        has_performance_limit_reports: bool = 1,
        has_hot_power_resources: bool = 2,
        has_plug_reports: bool = 3,
        has_error_interface: bool = 4,
        has_continuous_performance: bool = 5,
        has_continuous_performance_2: bool = 6,
        has_platform_coordinated_idle: bool = 7,
        has_system_initiated_idle: bool = 8,
        has_fast_thermal_sampling: bool = 9,
        has_many_performance_states: bool = 10,
        has_generic_events: bool = 11,
        has_diverse_highest_performance: bool = 12,
        has_interrupt_sources: bool = 13,
        has_flexible_performance_registers: bool = 14,
        has_assisted_error_sources: bool = 15,
        has_several_performance_channels: bool = 16,
        has_generic_initiators: bool = 17,
        has_native_serial_bus_4: bool = 18,
        has_charge_limiting: bool = 19,
        has_runtime_mechanism: bool = 21,
        has_fixed_hardware_regions: bool = 22,
    }
}

bits! {
    pub struct PeripheralBusSupport: u32 {
        has_extended_configuration: bool = 0,
        has_active_state_power_management: bool = 1,
        has_clock_power_management: bool = 2,
        has_segment_groups: bool = 3,
        has_message_interrupts: bool = 4,
        has_disconnect_recovery: bool = 7,
        has_register_plug_records: bool = 8,
    }
}

bits! {
    pub struct PeripheralBusControl: u32 {
        native_plug: bool = 0,
        standard_plug: bool = 1,
        power_management_events: bool = 2,
        advanced_error_reporting: bool = 3,
        capability_structures: bool = 4,
        latency_tolerance: bool = 5,
        downstream_port_containment: bool = 7,
    }
}

bits! {
    pub struct ComputeLinkSupport: u32 {
        has_first_port_registers: bool = 0,
        has_second_port_registers: bool = 1,
        has_protocol_error_reporting: bool = 2,
        has_native_plug: bool = 3,
    }
}

bits! {
    pub struct ComputeLinkControl: u32 {
        memory_error_reporting: bool = 0,
    }
}

bits! {
    pub struct SerialBusTunnels: u32 {
        carries_serial_bus_3: bool = 0,
        carries_display_port: bool = 1,
        carries_express: bool = 2,
        connects_domains: bool = 3,
    }
}

impl Device {
    pub fn negotiate(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        interface: &CapabilityInterface,
        capabilities: &mut [u32],
        is_query: bool,
    ) -> Result<Option<NegotiationFlags>> {
        let mut memory = [0; LONGEST];
        let mut writer = Writer::new(&mut memory);
        writer.write(&NegotiationFlags {
            is_query,
            ..NegotiationFlags::default()
        })?;
        for capability in &*capabilities {
            writer.write(capability)?;
        }
        let count = capabilities.len().saturating_add(1);
        let arguments = [
            Object::Buffer(interface.identifier.as_bytes()),
            Object::Integer(interface.revision.into()),
            Object::Integer(count.try_into()?),
            Object::Buffer(writer.finish()),
        ];
        let Some(answer) = machine.query::<&[u8]>(host, self.node(), NEGOTIATE, &arguments)? else {
            return Ok(None);
        };
        let length = count.saturating_mul(size_of::<u32>());
        let mut reader = Reader::new(answer).split(length)?;
        let flags = reader.read()?;
        for capability in capabilities {
            *capability = reader.read()?;
        }
        Ok(Some(flags))
    }
}
