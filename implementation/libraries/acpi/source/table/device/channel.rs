// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The platform communications channel table (PCCT) and the headers of the shared memory it locates.

use crate::foundation::address::GenericAddress;
use crate::foundation::bits::bits;
use crate::foundation::layout::Layout;
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

const SIGNATURE_BASE: u32 = 0x5043_4300;

record! {
    pub struct CommunicationChannels<'data> {
        flags: ChannelFlags,
        _: 8,
        channels: List<'data, Channel<'data>>,
    }
}

impl<'data> Description<'data> for CommunicationChannels<'data> {
    const SIGNATURE: [u8; 4] = *b"PCCT";
    const REVISION: u8 = 2;
}

bits! {
    pub struct ChannelFlags: u32 {
        has_platform_interrupt: bool = 0,
    }
}

tagged! {
    pub enum Channel<'data> in Frame<u8, 0, u8> {
        Generic(GenericChannel) = 0,
        Reduced(ReducedChannel) = 1,
        AcknowledgedReduced(AcknowledgedReducedChannel) = 2,
        Initiator(ExtendedChannel) = 3,
        Responder(ExtendedChannel) = 4,
        Register(RegisterChannel) = 5,
    }
}

record! {
    pub struct RegisterUpdate {
        register: GenericAddress,
        preserve: u64,
        write: u64,
    }
}

record! {
    pub struct RegisterCheck {
        register: GenericAddress,
        mask: u64,
    }
}

bits! {
    pub struct ChannelInterruptFlags: u8 {
        is_active_low: bool = 0,
        is_edge_triggered: bool = 1,
    }
}

record! {
    pub struct GenericChannel {
        _: 8,
        address: u64,
        length: u64,
        doorbell: RegisterUpdate,
        latency_microseconds: u32,
        maximum_rate: u32,
        minimum_turnaround_microseconds: u16,
    }
}

record! {
    pub struct ReducedChannel {
        _: 2,
        interrupt: u32,
        flags: ChannelInterruptFlags,
        _: 1,
        address: u64,
        length: u64,
        doorbell: RegisterUpdate,
        latency_microseconds: u32,
        maximum_rate: u32,
        minimum_turnaround_microseconds: u16,
    }
}

record! {
    pub struct AcknowledgedReducedChannel {
        _: 2,
        interrupt: u32,
        flags: ChannelInterruptFlags,
        _: 1,
        address: u64,
        length: u64,
        doorbell: RegisterUpdate,
        latency_microseconds: u32,
        maximum_rate: u32,
        minimum_turnaround_microseconds: u16,
        acknowledgement: RegisterUpdate,
    }
}

record! {
    pub struct ExtendedChannel {
        _: 2,
        interrupt: u32,
        flags: ChannelInterruptFlags,
        _: 1,
        address: u64,
        length: u32,
        doorbell: RegisterUpdate,
        latency_microseconds: u32,
        maximum_rate: u32,
        minimum_turnaround_microseconds: u32,
        acknowledgement: RegisterUpdate,
        _: 8,
        completion: RegisterCheck,
        completion_update: RegisterUpdate,
        error: RegisterCheck,
    }
}

record! {
    pub struct RegisterChannel {
        _: 2,
        version: u16 = 1,
        address: u64,
        length: u64,
        doorbell: RegisterUpdate,
        completion: RegisterCheck,
        error: RegisterCheck,
        latency_microseconds: u32,
        minimum_turnaround_microseconds: u32,
    }
}

pub trait ChannelMessage<'data>: Layout<'data> {
    const COMMAND: u32;
}

#[must_use]
pub fn signature(channel: u8) -> u32 {
    SIGNATURE_BASE | u32::from(channel)
}

record! {
    pub struct ChannelRegion {
        signature: u32,
        command: ChannelCommand,
        status: ChannelStatus,
    }
}

bits! {
    pub struct ChannelCommand: u16 {
        code: u8 = 0..=7,
        announces_completion: bool = 15,
    }
}

bits! {
    pub struct ChannelStatus: u16 {
        is_complete: bool = 0,
        has_platform_interrupt: bool = 1,
        has_failed: bool = 2,
        has_platform_notification: bool = 3,
    }
}

record! {
    pub struct ExtendedChannelRegion {
        signature: u32,
        flags: ExtendedChannelFlags,
        length: u32,
        command: u32,
    }
}

bits! {
    pub struct ExtendedChannelFlags: u32 {
        announces_completion: bool = 0,
    }
}
