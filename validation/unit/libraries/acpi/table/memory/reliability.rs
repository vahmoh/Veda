// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the second reliability feature table and of its shared memory.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::device::channel::ChannelMessage;
use acpi::table::memory::reliability::{
    AbsentAddress, AddressTranslation, BackgroundScrubbing, BackgroundScrubbingFlags,
    LogicalAddress, LogicalTranslation, LogicalTranslationCommand, MemoryLogicalAddress,
    ReliabilityBlock, ReliabilityCapabilities, ReliabilityChannel, ReliabilityFeature,
    ReliabilityFeatures, ReliabilityMessage, ReportedScrubbingRate, RequestedScrubbingRate,
    TranslationCommand, TranslationOutcome, VendorLogicalAddress,
};
use acpi::table::memory::scrubbing::{AddressExtent, MemoryCommandOutcome, ScrubbingCommand};

use crate::{assert_encoding, assert_table, codes, positions, seal, wire};

#[test]
fn channels_serve_features() {
    let channels = [
        ReliabilityChannel {
            channel: 1,
            feature: ReliabilityFeature::Memory,
            instance: 2,
        },
        ReliabilityChannel {
            channel: 3,
            feature: ReliabilityFeature::Unknown(0x80),
            instance: 4,
        },
    ];
    let expected = ReliabilityFeatures {
        channels: List::new(&channels),
    };
    let content = wire![
        0_u16,
        2_u16,
        [1_u8, 0, 0, 0],
        2_u32,
        [3_u8, 0, 0, 0x80],
        4_u32
    ];
    assert_table(&expected, &seal(*b"RAS2", 1, &content));
}

#[test]
fn the_message_carries_parameter_blocks() {
    let blocks = [
        ReliabilityBlock::Patrol(BackgroundScrubbing {
            version: 1,
            command: ScrubbingCommand::GetParameters,
            requested: AddressExtent {
                address: 1,
                length: 2,
            },
            actual: AddressExtent {
                address: 3,
                length: 4,
            },
            flags: BackgroundScrubbingFlags { is_running: true },
            reported: ReportedScrubbingRate {
                current_hours: 24,
                minimum_hours: 1,
                maximum_hours: 255,
            },
            requested_rate: RequestedScrubbingRate {
                is_background: true,
                hours: 12,
            },
            extended_parameters: None,
            rate_description: &[],
        }),
        ReliabilityBlock::LogicalTranslation(LogicalTranslation {
            version: 1,
            command: LogicalTranslationCommand::GetPhysicalAddress,
            instance: 2,
            logical_address: 3,
            physical_address: 4,
            has_failed: 1,
        }),
    ];
    let message = ReliabilityMessage {
        version: 3,
        capabilities: ReliabilityCapabilities {
            scrubs_memory: true,
            translates_logical_addresses: false,
            translates_addresses: true,
        },
        requested_capabilities: ReliabilityCapabilities {
            translates_logical_addresses: true,
            ..ReliabilityCapabilities::default()
        },
        outcome: MemoryCommandOutcome::Success,
        blocks: List::new(&blocks),
    };
    let bytes = wire![
        3_u16,
        5_u64,
        0_u64,
        2_u64,
        0_u64,
        2_u16,
        0_u32,
        [0_u16, 1, 52, 1].map(u16::to_le_bytes).concat(),
        1_u64,
        2_u64,
        3_u64,
        4_u64,
        1_u32,
        [24_u8, 1, 255, 0],
        [1_u8, 12, 0, 0],
        [1_u16, 1, 36, 1].map(u16::to_le_bytes).concat(),
        2_u64,
        3_u64,
        4_u64,
        1_u32,
    ];
    assert_encoding(&message, &bytes);
    assert_eq!(ReliabilityMessage::COMMAND, 1);
    let described = BackgroundScrubbing {
        extended_parameters: Some(1),
        rate_description: &[2; 256],
        ..BackgroundScrubbing::default()
    };
    assert_encoding(&described, &wire![[0_u8; 52], 1_u32, [2_u8; 256]]);
}

#[test]
fn physical_addresses_translate_both_ways() {
    let request = ReliabilityBlock::AddressTranslation(AddressTranslation {
        command: TranslationCommand::GetLogicalAddress,
        physical_address: 0x1234,
        ..AddressTranslation::default()
    });
    let header = |length: u16, command: u16| [2, 0x0100, length, command];
    let bytes = wire![
        header(28, 1).map(u16::to_le_bytes).concat(),
        0x1234_u64,
        0_u32,
        [0xFF_u8, 0xFF, 0, 0],
        [0_u8; 4],
    ];
    assert_encoding(&request, &bytes);
    let answer = ReliabilityBlock::AddressTranslation(AddressTranslation {
        outcome: TranslationOutcome::UnsupportedAddress,
        device_handle: 0x11,
        logical_address: LogicalAddress::Memory(MemoryLogicalAddress {
            row: 1,
            column: 2,
            rank: 3,
            bank: 4,
            bank_group: 5,
            byte: 6,
            chip: 7,
            node: 8,
            card: 9,
            module: 10,
        }),
        ..AddressTranslation::default()
    });
    let bytes = wire![
        header(50, 0).map(u16::to_le_bytes).concat(),
        0_u64,
        0x2000_0000_u32,
        [0x11_u8, 0, 0, 0],
        [1_u8, 0, 22, 0],
        1_u32,
        2_u32,
        3_u32,
        [4_u8, 5, 6, 7],
        [8_u8, 0, 9, 0, 10, 0],
    ];
    assert_encoding(&answer, &bytes);
}

#[test]
fn logical_addresses_measure_what_follows_them() {
    let vendor = LogicalAddress::Vendor(VendorLogicalAddress {
        vendor: *b"ACME",
        format: 1,
        data: b"slot",
    });
    let bytes = wire![[0xFF_u8, 0, 12, 0], b"ACME", 1_u32, b"slot"];
    assert_encoding(&vendor, &bytes);
    assert_encoding(&LogicalAddress::Absent(AbsentAddress {}), &[0; 4]);
    let unknown = LogicalAddress::Unknown {
        kind: 7,
        data: &[7, 0, 2, 0, 1, 2],
    };
    assert_encoding(&unknown, &[7, 0, 2, 0, 1, 2]);
    assert_eq!(
        Reader::new(&[1, 0, 22, 0, 1]).read::<LogicalAddress<'_>>(),
        Err(Error::UnexpectedEnd { position: 0 })
    );
}

#[test]
fn every_name_has_its_code() {
    codes! {
        TranslationCommand: u16 {
            GetLogicalAddress = 1,
            GetPhysicalAddress = 2,
        }
        TranslationOutcome: u32 {
            Success = 0,
            Failure = 1,
            UnsupportedCommand = 0x1000_0000,
            UnsupportedAddress = 0x2000_0000,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ReportedScrubbingRate {
            current_hours = 0..=7,
            minimum_hours = 8..=15,
            maximum_hours = 16..=23,
        }
        RequestedScrubbingRate {
            is_background = 0,
            hours = 8..=15,
        }
    }
}
