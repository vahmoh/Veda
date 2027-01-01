// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the first reliability feature table and of its shared memory.

use acpi::foundation::list::List;
use acpi::table::device::channel::ChannelMessage;
use acpi::table::memory::scrubbing::{
    AddressExtent, MemoryCommandOutcome, PatrolScrubbing, PatrolScrubbingFlags, ScrubbingBlock,
    ScrubbingCapabilities, ScrubbingCommand, ScrubbingFeature, ScrubbingMessage, ScrubbingSpeed,
};

use crate::{assert_encoding, assert_table, codes, positions, seal, wire};

#[test]
fn the_table_names_a_channel() {
    let expected = ScrubbingFeature {
        channel: *b"\x01___________",
    };
    let content = b"\x01___________";
    assert_table(&expected, &seal(*b"RASF", 1, content));
}

#[test]
fn the_message_carries_parameter_blocks() {
    let blocks = [ScrubbingBlock::Patrol(PatrolScrubbing {
        version: 1,
        command: ScrubbingCommand::Start,
        requested: AddressExtent {
            address: 1,
            length: 2,
        },
        actual: AddressExtent {
            address: 3,
            length: 4,
        },
        flags: PatrolScrubbingFlags {
            is_running: true,
            speed: ScrubbingSpeed::Medium,
        },
        requested_speed: ScrubbingSpeed::Fast,
    })];
    let message = ScrubbingMessage {
        version: 3,
        capabilities: ScrubbingCapabilities {
            scrubs_in_hardware: true,
            flushes_processor_caches: true,
            mirrors_persistent_memory: true,
            ..ScrubbingCapabilities::default()
        },
        requested_capabilities: ScrubbingCapabilities {
            exposes_hardware_scrubbing: true,
            flushes_memory_controllers: true,
            ..ScrubbingCapabilities::default()
        },
        outcome: MemoryCommandOutcome::Busy,
        blocks: List::new(&blocks),
    };
    let bytes = wire![
        3_u16, 0x15_u64, 0_u64, 0x0A_u64, 0_u64, 1_u16, 3_u32, 0_u16, 1_u16, 43_u16, 2_u16, 1_u64,
        2_u64, 3_u64, 4_u64, 9_u16, 7_u8,
    ];
    assert_encoding(&message, &bytes);
    assert_eq!(ScrubbingMessage::COMMAND, 1);
    assert_eq!(ScrubbingMessage::default().version, 1);
    assert_eq!(PatrolScrubbing::default().version, 1);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        MemoryCommandOutcome: u32 {
            Success = 0,
            Invalid = 1,
            Unsupported = 2,
            Busy = 3,
            Failed = 4,
            Aborted = 5,
            InvalidData = 6,
        }
        ScrubbingCommand: u16 {
            GetParameters = 1,
            Start = 2,
            Stop = 3,
        }
        ScrubbingSpeed: u8 {
            Slow = 0,
            Medium = 4,
            Fast = 7,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        PatrolScrubbingFlags {
            is_running = 0,
            speed = 1..=3,
        }
    }
}
