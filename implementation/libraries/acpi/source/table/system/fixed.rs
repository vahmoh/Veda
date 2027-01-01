// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The fixed description table (FADT), which locates registers and lists features.

use crate::foundation::address::GenericAddress;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::record::record;
use crate::foundation::text::FixedText;
use crate::table::system::header::Description;

record! {
    pub struct FixedDescription {
        control_structure: u32,
        definition_block: u32,
        interrupt_model: u8,
        profile: PowerProfile,
        interrupt: u16,
        command_port: u32,
        enable_command: u8,
        disable_command: u8,
        hibernate_command: u8,
        performance_command: u8,
        first_event_block: u32,
        second_event_block: u32,
        first_control_block: u32,
        second_control_block: u32,
        auxiliary_control_block: u32,
        timer_block: u32,
        first_general_block: u32,
        second_general_block: u32,
        event_length: u8,
        control_length: u8,
        auxiliary_control_length: u8,
        timer_length: u8,
        first_general_length: u8,
        second_general_length: u8,
        second_general_base: u8,
        idle_command: u8,
        second_idle_latency: u16,
        third_idle_latency: u16,
        flush_size: u16,
        flush_stride: u16,
        duty_offset: u8,
        duty_width: u8,
        day_alarm: u8,
        month_alarm: u8,
        century: u8,
        boot: BootFeatures,
        _: 1,
        features: FixedFeatures,
        reset_register: Option<GenericAddress>,
        reset_value: Option<u8>,
        arm_boot: Option<ArmBootFeatures>,
        minor_revision: Option<u8>,
        extended: Option<ExtendedBlocks>,
        sleep_control: Option<GenericAddress>,
        sleep_status: Option<GenericAddress>,
        hypervisor: Option<FixedText<8>>,
    }
}

record! {
    pub struct ExtendedBlocks {
        control_structure: u64,
        definition_block: u64,
        first_event: GenericAddress,
        second_event: GenericAddress,
        first_control: GenericAddress,
        second_control: GenericAddress,
        auxiliary_control: GenericAddress,
        timer: GenericAddress,
        first_general: GenericAddress,
        second_general: GenericAddress,
    }
}

enumeration! {
    pub enum PowerProfile: u8 {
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
}

bits! {
    pub struct BootFeatures: u16 {
        has_legacy_devices: bool = 0,
        has_keyboard_controller: bool = 1,
        lacks_video_graphics_array: bool = 2,
        lacks_message_signaled_interrupts: bool = 3,
        forbids_link_power_management: bool = 4,
        lacks_real_time_clock: bool = 5,
    }
}

bits! {
    pub struct ArmBootFeatures: u16 {
        has_power_coordination: bool = 0,
        coordinates_through_hypervisor: bool = 1,
    }
}

bits! {
    pub struct FixedFeatures: u32 {
        has_cache_invalidation: bool = 0,
        has_cache_flush: bool = 1,
        has_first_idle_state: bool = 2,
        has_multiprocessor_second_idle_state: bool = 3,
        lacks_power_button: bool = 4,
        lacks_sleep_button: bool = 5,
        lacks_clock_status: bool = 6,
        clock_wakes_from_hibernation: bool = 7,
        has_wide_timer: bool = 8,
        is_dockable: bool = 9,
        has_reset_register: bool = 10,
        is_sealed: bool = 11,
        is_headless: bool = 12,
        needs_sleep_instruction: bool = 13,
        has_express_wake: bool = 14,
        prefers_platform_clock: bool = 15,
        keeps_clock_status: bool = 16,
        has_remote_power_on: bool = 17,
        needs_cluster_routing: bool = 18,
        needs_physical_routing: bool = 19,
        is_hardware_reduced: bool = 20,
        has_efficient_idle: bool = 21,
        cache_persistence: CachePersistence = 22..=23,
    }
}

impl FixedFeatures {
    const fn without_fixed_hardware(self) -> Self {
        Self {
            has_cache_flush: false,
            has_first_idle_state: false,
            has_multiprocessor_second_idle_state: false,
            clock_wakes_from_hibernation: false,
            has_wide_timer: false,
            needs_sleep_instruction: false,
            has_express_wake: false,
            keeps_clock_status: false,
            has_remote_power_on: false,
            ..self
        }
    }
}

enumeration! {
    pub enum CachePersistence: u8 {
        Unreported = 0,
        Volatile = 1,
        Persistent = 2,
    }
}

impl Description<'_> for FixedDescription {
    const SIGNATURE: [u8; 4] = *b"FACP";
    const REVISION: u8 = 6;
}

impl FixedDescription {
    #[must_use]
    pub fn effective(&self) -> Self {
        match self.extended {
            None => self.without_reserved_fields(),
            Some(blocks) if self.features.is_hardware_reduced => {
                self.without_fixed_hardware(blocks)
            }
            Some(_) => *self,
        }
    }

    fn without_reserved_fields(&self) -> Self {
        Self {
            profile: PowerProfile::Unspecified,
            performance_command: 0,
            idle_command: 0,
            boot: BootFeatures {
                has_legacy_devices: true,
                has_keyboard_controller: true,
                ..BootFeatures::default()
            },
            features: FixedFeatures {
                is_hardware_reduced: false,
                ..self.features
            },
            ..*self
        }
    }

    fn without_fixed_hardware(&self, blocks: ExtendedBlocks) -> Self {
        Self {
            control_structure: self.control_structure,
            definition_block: self.definition_block,
            interrupt_model: self.interrupt_model,
            profile: self.profile,
            second_idle_latency: u16::MAX,
            third_idle_latency: u16::MAX,
            boot: self.boot,
            features: self.features.without_fixed_hardware(),
            reset_register: self.reset_register,
            reset_value: self.reset_value,
            arm_boot: self.arm_boot,
            minor_revision: self.minor_revision,
            extended: Some(ExtendedBlocks {
                control_structure: blocks.control_structure,
                definition_block: blocks.definition_block,
                ..ExtendedBlocks::default()
            }),
            sleep_control: self.sleep_control,
            sleep_status: self.sleep_status,
            hypervisor: self.hypervisor,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn control_structure_address(&self) -> u64 {
        let extended = self.extended.map_or(0, |blocks| blocks.control_structure);
        prefer(extended, self.control_structure)
    }

    #[must_use]
    pub fn definition_block_address(&self) -> u64 {
        let extended = self.extended.map_or(0, |blocks| blocks.definition_block);
        prefer(extended, self.definition_block)
    }
}

fn prefer(extended: u64, legacy: u32) -> u64 {
    if extended == 0 {
        legacy.into()
    } else {
        extended
    }
}
