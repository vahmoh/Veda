// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The memory power state table (MPST), which lists the memory that can save power.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::table::device::channel::ChannelMessage;
use crate::table::memory::scrubbing::MemoryCommandOutcome;
use crate::table::system::header::Description;

record! {
    pub struct MemoryPower<'data> {
        channel: u8,
        _: 3,
        let count: u16 = nodes,
        _: 2,
        nodes: List<'data, MemoryPowerNode<'data>>[count],
        let characteristic_count: u16 = characteristics,
        _: 2,
        characteristics: List<'data, MemoryPowerCharacteristics>[characteristic_count],
    }
}

impl<'data> Description<'data> for MemoryPower<'data> {
    const SIGNATURE: [u8; 4] = *b"MPST";
    const REVISION: u8 = 1;
}

record! {
    pub struct MemoryPowerNode<'data> in Span<u32, 4> {
        flags: MemoryPowerNodeFlags,
        _: 1,
        identifier: u16,
        _: 4,
        address: u64,
        length: u64,
        let state_count: u32 = states,
        let component_count: u32 = components,
        states: List<'data, MemoryPowerState>[state_count],
        components: List<'data, u16>[component_count],
    }
}

bits! {
    pub struct MemoryPowerNodeFlags: u8 {
        is_enabled: bool = 0,
        is_managed: bool = 1,
        is_hot_pluggable: bool = 2,
    }
}

record! {
    pub struct MemoryPowerState {
        value: u8,
        characteristics: u8,
    }
}

record! {
    pub struct MemoryPowerCharacteristics {
        format: CharacteristicsFormat,
        flags: CharacteristicsFlags,
        _: 2,
        average_milliwatts: u32,
        relative_saving: u32,
        exit_latency_nanoseconds: u64,
        _: 8,
    }
}

bits! {
    pub struct CharacteristicsFormat: u8 {
        identifier: u8 = 0..=5,
        revision: u8 = 6..=7,
    }
}

bits! {
    pub struct CharacteristicsFlags: u8 {
        preserves_memory: bool = 0,
        is_entered_automatically: bool = 1,
        is_left_automatically: bool = 2,
    }
}

record! {
    pub struct MemoryPowerMessage {
        command: MemoryPowerCommand,
        status: MemoryPowerStatus,
        state: u32,
        node: u32,
        consumed_energy: u64,
        expected_average_power: u64,
    }
}

impl ChannelMessage<'_> for MemoryPowerMessage {
    const COMMAND: u32 = 3;
}

enumeration! {
    pub enum MemoryPowerCommand: u32 {
        GetState = 1,
        SetState = 2,
        GetAveragePower = 3,
        GetConsumedEnergy = 4,
    }
}

bits! {
    pub struct MemoryPowerStatus: u32 {
        outcome: MemoryCommandOutcome = 0..=3,
        has_background_activity: bool = 4,
    }
}
