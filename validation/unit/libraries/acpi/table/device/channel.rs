// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the communications channels: every kind of channel and the headers of their memory.

use acpi::foundation::address::GenericAddress;
use acpi::foundation::list::List;
use acpi::table::device::channel::{
    AcknowledgedReducedChannel, Channel, ChannelCommand, ChannelFlags, ChannelInterruptFlags,
    ChannelRegion, ChannelStatus, CommunicationChannels, ExtendedChannel, ExtendedChannelFlags,
    ExtendedChannelRegion, GenericChannel, ReducedChannel, RegisterChannel, RegisterCheck,
    RegisterUpdate, signature,
};

use crate::{assert_encoding, assert_table, positions, register, seal, wire};

const fn cell(address: u64) -> GenericAddress {
    GenericAddress {
        width: 32,
        address,
        ..GenericAddress::ABSENT
    }
}

const fn update(address: u64) -> RegisterUpdate {
    RegisterUpdate {
        register: cell(address),
        preserve: 1,
        write: 2,
    }
}

const fn check(address: u64) -> RegisterCheck {
    RegisterCheck {
        register: cell(address),
        mask: 3,
    }
}

fn encoded_update(address: u64) -> Vec<u8> {
    wire![register(0, 32, 0, 0, address), 1_u64, 2_u64]
}

fn encoded_check(address: u64) -> Vec<u8> {
    wire![register(0, 32, 0, 0, address), 3_u64]
}

const FLAGS: ChannelInterruptFlags = ChannelInterruptFlags {
    is_active_low: true,
    is_edge_triggered: true,
};

fn encoded_channels() -> Vec<u8> {
    let common = wire![
        0x1000_u64,
        0x100_u64,
        encoded_update(0x10),
        4_u32,
        5_u32,
        6_u16,
    ];
    let extended = wire![
        7_u32,
        [3_u8, 0],
        0x1000_u64,
        0x100_u32,
        encoded_update(0x10),
        4_u32,
        5_u32,
        6_u32,
        encoded_update(0x20),
        0_u64,
        encoded_check(0x30),
        encoded_update(0x40),
        encoded_check(0x50),
    ];
    wire![
        [0_u8, 62, 0, 0, 0, 0, 0, 0],
        common.clone(),
        [1_u8, 62, 7, 0, 0, 0, 3, 0],
        common.clone(),
        [2_u8, 90, 7, 0, 0, 0, 3, 0],
        common,
        encoded_update(0x20),
        [3_u8, 164],
        extended.clone(),
        [4_u8, 164],
        extended,
        [5_u8, 96, 1, 0],
        0x1000_u64,
        0x100_u64,
        encoded_update(0x10),
        encoded_check(0x20),
        encoded_check(0x30),
        4_u32,
        5_u32,
    ]
}

#[test]
fn every_channel_survives_the_trip() {
    let extended = ExtendedChannel {
        interrupt: 7,
        flags: FLAGS,
        address: 0x1000,
        length: 0x100,
        doorbell: update(0x10),
        latency_microseconds: 4,
        maximum_rate: 5,
        minimum_turnaround_microseconds: 6,
        acknowledgement: update(0x20),
        completion: check(0x30),
        completion_update: update(0x40),
        error: check(0x50),
    };
    let channels = [
        Channel::Generic(GenericChannel {
            address: 0x1000,
            length: 0x100,
            doorbell: update(0x10),
            latency_microseconds: 4,
            maximum_rate: 5,
            minimum_turnaround_microseconds: 6,
        }),
        Channel::Reduced(ReducedChannel {
            interrupt: 7,
            flags: FLAGS,
            address: 0x1000,
            length: 0x100,
            doorbell: update(0x10),
            latency_microseconds: 4,
            maximum_rate: 5,
            minimum_turnaround_microseconds: 6,
        }),
        Channel::AcknowledgedReduced(AcknowledgedReducedChannel {
            interrupt: 7,
            flags: FLAGS,
            address: 0x1000,
            length: 0x100,
            doorbell: update(0x10),
            latency_microseconds: 4,
            maximum_rate: 5,
            minimum_turnaround_microseconds: 6,
            acknowledgement: update(0x20),
        }),
        Channel::Initiator(extended),
        Channel::Responder(extended),
        Channel::Register(RegisterChannel {
            address: 0x1000,
            length: 0x100,
            doorbell: update(0x10),
            completion: check(0x20),
            error: check(0x30),
            latency_microseconds: 4,
            minimum_turnaround_microseconds: 5,
            ..RegisterChannel::default()
        }),
    ];
    let expected = CommunicationChannels {
        flags: ChannelFlags {
            has_platform_interrupt: true,
        },
        channels: List::new(&channels),
    };
    let content = wire![1_u32, 0_u64, encoded_channels()];
    assert_table(&expected, &seal(*b"PCCT", 2, &content));
}

#[test]
fn shared_memory_starts_with_a_header() {
    assert_eq!(signature(0), 0x5043_4300);
    let region = ChannelRegion {
        signature: signature(3),
        command: ChannelCommand {
            code: 9,
            announces_completion: true,
        },
        status: ChannelStatus {
            is_complete: true,
            has_platform_interrupt: false,
            has_failed: true,
            has_platform_notification: true,
        },
    };
    assert_encoding(&region, b"\x03CCP\x09\x80\x0D\x00");
    let region = ExtendedChannelRegion {
        signature: signature(0xFF),
        flags: ExtendedChannelFlags {
            announces_completion: true,
        },
        length: 8,
        command: 9,
    };
    assert_encoding(&region, &wire![0x5043_43FF_u32, 1_u32, 8_u32, 9_u32]);
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ChannelCommand {
            code = 0..=7,
            announces_completion = 15,
        }
    }
}
