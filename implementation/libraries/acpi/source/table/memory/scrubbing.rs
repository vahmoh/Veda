// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The first reliability feature table (RASF) and its shared memory for scrubbing.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::device::channel::ChannelMessage;
use crate::table::system::header::Description;

record! {
    pub struct ScrubbingFeature {
        channel: [u8; 12],
    }
}

impl Description<'_> for ScrubbingFeature {
    const SIGNATURE: [u8; 4] = *b"RASF";
    const REVISION: u8 = 1;
}

record! {
    pub struct ScrubbingMessage<'data> {
        version: u16 = 1,
        capabilities: ScrubbingCapabilities,
        _: 8,
        requested_capabilities: ScrubbingCapabilities,
        _: 8,
        let count: u16 = blocks,
        outcome: MemoryCommandOutcome,
        blocks: List<'data, ScrubbingBlock<'data>>[count ..],
    }
}

impl<'data> ChannelMessage<'data> for ScrubbingMessage<'data> {
    const COMMAND: u32 = 1;
}

bits! {
    pub struct ScrubbingCapabilities: u64 {
        scrubs_in_hardware: bool = 0,
        exposes_hardware_scrubbing: bool = 1,
        flushes_processor_caches: bool = 2,
        flushes_memory_controllers: bool = 3,
        mirrors_persistent_memory: bool = 4,
    }
}

enumeration! {
    pub enum MemoryCommandOutcome: u32 {
        Success = 0,
        Invalid = 1,
        Unsupported = 2,
        Busy = 3,
        Failed = 4,
        Aborted = 5,
        InvalidData = 6,
    }
}

tagged! {
    pub enum ScrubbingBlock<'data> in Frame<u16, 2, u16> {
        Patrol(PatrolScrubbing) = 0,
    }
}

record! {
    pub struct PatrolScrubbing {
        _: 2,
        version: u16 = 1,
        _: 2,
        command: ScrubbingCommand,
        requested: AddressExtent,
        actual: AddressExtent,
        flags: PatrolScrubbingFlags,
        requested_speed: ScrubbingSpeed,
    }
}

enumeration! {
    pub enum ScrubbingCommand: u16 {
        GetParameters = 1,
        Start = 2,
        Stop = 3,
    }
}

record! {
    pub struct AddressExtent {
        address: u64,
        length: u64,
    }
}

bits! {
    pub struct PatrolScrubbingFlags: u16 {
        is_running: bool = 0,
        speed: ScrubbingSpeed = 1..=3,
    }
}

enumeration! {
    pub enum ScrubbingSpeed: u8 {
        Slow = 0,
        Medium = 4,
        Fast = 7,
    }
}
