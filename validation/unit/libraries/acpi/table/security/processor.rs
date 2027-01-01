// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the mailboxes of security processors.

use acpi::foundation::list::List;
use acpi::table::security::processor::{
    NamespaceMailbox, SecureProcessor, SecureProcessorRegisters, SecureProcessorStructure,
    SecurityProcessorChannel, SecurityProcessorChannels, VirtualizationMailbox,
};

use crate::{assert_table, seal, wire};

#[test]
fn every_mailbox_survives_the_trip() {
    let structures = [
        SecureProcessorStructure::Global(SecureProcessorRegisters {
            feature_address: 1,
            interrupt_enable_address: 2,
            interrupt_status_address: 3,
        }),
        SecureProcessorStructure::VirtualizationMailbox(VirtualizationMailbox {
            interrupt: 4,
            command_address: 5,
            low_buffer_address: 6,
            high_buffer_address: 7,
        }),
        SecureProcessorStructure::NamespaceMailbox(NamespaceMailbox { command_address: 8 }),
    ];
    let expected = SecureProcessor {
        structures: List::new(&structures),
    };
    let content = wire![
        3_u32,
        [0_u8, 0, 32, 0, 0, 0, 0, 0],
        1_u64,
        2_u64,
        3_u64,
        [1_u8, 0, 32, 0, 4, 0, 0, 0],
        5_u64,
        6_u64,
        7_u64,
        [2_u8, 0, 32, 0, 0, 0, 0, 0],
        8_u64,
        [0_u8; 16],
    ];
    assert_table(&expected, &seal(*b"ASPT", 1, &content));
}

#[test]
fn channels_have_doorbells() {
    let channel = SecurityProcessorChannel {
        address: 1,
        request_doorbell_address: 2,
        reply_doorbell_address: 3,
        length: 4,
        interrupt: 5,
        parameters: [6, 7],
    };
    let channels = [channel, SecurityProcessorChannel::default()];
    let expected = SecurityProcessorChannels {
        protocol: 9,
        channels: List::new(&channels),
    };
    let content = wire![
        9_u32, 1_u64, 2_u64, 3_u64, 4_u32, 5_u32, 6_u32, 7_u32, [0_u8; 40],
    ];
    assert_table(&expected, &seal(*b"MHSP", 1, &content));
}
