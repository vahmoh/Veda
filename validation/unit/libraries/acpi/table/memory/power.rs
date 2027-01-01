// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the memory power state table and of its shared memory region.

use acpi::foundation::list::List;
use acpi::table::device::channel::ChannelMessage;
use acpi::table::memory::power::{
    CharacteristicsFlags, CharacteristicsFormat, MemoryPower, MemoryPowerCharacteristics,
    MemoryPowerCommand, MemoryPowerMessage, MemoryPowerNode, MemoryPowerNodeFlags,
    MemoryPowerState, MemoryPowerStatus,
};
use acpi::table::memory::scrubbing::MemoryCommandOutcome;

use crate::{assert_encoding, assert_table, codes, positions, seal, wire};

#[test]
fn nodes_list_their_states_and_components() {
    let states = [
        MemoryPowerState {
            value: 0,
            characteristics: 0,
        },
        MemoryPowerState {
            value: 1,
            characteristics: 1,
        },
    ];
    let components = [0x11, 0x12, 0x13];
    let nodes = [
        MemoryPowerNode {
            flags: MemoryPowerNodeFlags {
                is_enabled: true,
                is_managed: true,
                is_hot_pluggable: true,
            },
            identifier: 1,
            address: 0x1000,
            length: 0x2000,
            states: List::new(&states),
            components: List::new(&components),
        },
        MemoryPowerNode::default(),
    ];
    let characteristics = [MemoryPowerCharacteristics {
        format: CharacteristicsFormat {
            identifier: 1,
            revision: 1,
        },
        flags: CharacteristicsFlags {
            preserves_memory: true,
            is_entered_automatically: false,
            is_left_automatically: true,
        },
        average_milliwatts: 3000,
        relative_saving: 40,
        exit_latency_nanoseconds: 100_000,
    }];
    let content = wire![
        [2_u8, 0, 0, 0],
        2_u16,
        0_u16,
        [7_u8, 0],
        1_u16,
        42_u32,
        0x1000_u64,
        0x2000_u64,
        2_u32,
        3_u32,
        [0_u8, 0, 1, 1],
        [0x11_u16, 0x12, 0x13].map(u16::to_le_bytes).concat(),
        [0_u8, 0],
        0_u16,
        32_u32,
        [0_u8; 24],
        1_u16,
        0_u16,
        [0x41_u8, 5, 0, 0],
        3000_u32,
        40_u32,
        100_000_u64,
        0_u64,
    ];
    let expected = MemoryPower {
        channel: 2,
        nodes: List::new(&nodes),
        characteristics: List::new(&characteristics),
    };
    assert_table(&expected, &seal(*b"MPST", 1, &content));
}

#[test]
fn commands_travel_through_a_channel() {
    let message = MemoryPowerMessage {
        command: MemoryPowerCommand::SetState,
        status: MemoryPowerStatus {
            outcome: MemoryCommandOutcome::Aborted,
            has_background_activity: true,
        },
        state: 1,
        node: 2,
        consumed_energy: 3,
        expected_average_power: 4,
    };
    let bytes = wire![2_u32, 0x15_u32, 1_u32, 2_u32, 3_u64, 4_u64,];
    assert_encoding(&message, &bytes);
    assert_eq!(MemoryPowerMessage::COMMAND, 3);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        MemoryPowerCommand: u32 {
            GetState = 1,
            SetState = 2,
            GetAveragePower = 3,
            GetConsumedEnergy = 4,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        CharacteristicsFormat {
            identifier = 0..=5,
            revision = 6..=7,
        }
    }
}
