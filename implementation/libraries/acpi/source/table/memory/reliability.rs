// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The second reliability feature table (RAS2), its shared memory and its blocks.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::layout::patch;
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::foundation::writer::Writer;
use crate::table::device::channel::ChannelMessage;
use crate::table::memory::scrubbing::{AddressExtent, MemoryCommandOutcome, ScrubbingCommand};
use crate::table::system::header::Description;

const LOGICAL_HEADER_LENGTH: usize = 4;

record! {
    pub struct ReliabilityFeatures<'data> {
        _: 2,
        let count: u16 = channels,
        channels: List<'data, ReliabilityChannel>[count],
    }
}

impl<'data> Description<'data> for ReliabilityFeatures<'data> {
    const SIGNATURE: [u8; 4] = *b"RAS2";
    const REVISION: u8 = 1;
}

record! {
    pub struct ReliabilityChannel {
        channel: u8,
        _: 2,
        feature: ReliabilityFeature,
        instance: u32,
    }
}

enumeration! {
    pub enum ReliabilityFeature: u8 {
        Memory = 0,
    }
}

record! {
    pub struct ReliabilityMessage<'data> {
        version: u16,
        capabilities: ReliabilityCapabilities,
        _: 8,
        requested_capabilities: ReliabilityCapabilities,
        _: 8,
        let count: u16 = blocks,
        outcome: MemoryCommandOutcome,
        blocks: List<'data, ReliabilityBlock<'data>>[count ..],
    }
}

impl<'data> ChannelMessage<'data> for ReliabilityMessage<'data> {
    const COMMAND: u32 = 1;
}

bits! {
    pub struct ReliabilityCapabilities: u64 {
        scrubs_memory: bool = 0,
        translates_logical_addresses: bool = 1,
        translates_addresses: bool = 2,
    }
}

tagged! {
    pub enum ReliabilityBlock<'data> in Frame<u16, 2, u16> {
        Patrol(BackgroundScrubbing<'data>) = 0,
        LogicalTranslation(LogicalTranslation) = 1,
        AddressTranslation(AddressTranslation<'data>) = 2,
    }
}

record! {
    pub struct BackgroundScrubbing<'data> {
        _: 2,
        version: u16,
        _: 2,
        command: ScrubbingCommand,
        requested: AddressExtent,
        actual: AddressExtent,
        flags: BackgroundScrubbingFlags,
        reported: ReportedScrubbingRate,
        requested_rate: RequestedScrubbingRate,
        extended_parameters: Option<u32>,
        rate_description: &'data [u8],
    }
}

bits! {
    pub struct BackgroundScrubbingFlags: u32 {
        is_running: bool = 0,
    }
}

bits! {
    pub struct ReportedScrubbingRate: u32 {
        current_hours: u8 = 0..=7,
        minimum_hours: u8 = 8..=15,
        maximum_hours: u8 = 16..=23,
    }
}

bits! {
    pub struct RequestedScrubbingRate: u32 {
        is_background: bool = 0,
        hours: u8 = 8..=15,
    }
}

record! {
    pub struct LogicalTranslation {
        _: 2,
        version: u16,
        _: 2,
        command: LogicalTranslationCommand,
        instance: u64,
        logical_address: u64,
        physical_address: u64,
        has_failed: u32,
    }
}

enumeration! {
    pub enum LogicalTranslationCommand: u16 {
        GetPhysicalAddress = 1,
    }
}

record! {
    pub struct AddressTranslation<'data> {
        _: 2,
        version: u16 = 0x0100,
        _: 2,
        command: TranslationCommand,
        physical_address: u64,
        outcome: TranslationOutcome,
        device_handle: u16 = u16::MAX,
        _: 2,
        logical_address: LogicalAddress<'data>,
    }
}

enumeration! {
    pub enum TranslationCommand: u16 {
        GetLogicalAddress = 1,
        GetPhysicalAddress = 2,
    }
}

enumeration! {
    pub enum TranslationOutcome: u32 {
        Success = 0,
        Failure = 1,
        UnsupportedCommand = 0x1000_0000,
        UnsupportedAddress = 0x2000_0000,
    }
}

struct LogicalFrame;

impl LogicalFrame {
    fn open<'data>(reader: &mut Reader<'data>) -> Result<(u64, Reader<'data>)> {
        let [kind, length]: [u16; 2] = reader.clone().read()?;
        let length = LOGICAL_HEADER_LENGTH.saturating_add(length.into());
        Ok((kind.into(), reader.split(length)?))
    }

    fn close(writer: &mut Writer<'_>, start: usize, kind: u64) -> Result<()> {
        let kind = u16::try_from(kind)?;
        let content = start.saturating_add(LOGICAL_HEADER_LENGTH);
        let length = u16::try_from(writer.position().saturating_sub(content))?;
        patch(writer, start, &[kind, length])
    }
}

tagged! {
    pub enum LogicalAddress<'data> in LogicalFrame {
        Absent(AbsentAddress) = 0,
        Memory(MemoryLogicalAddress) = 1,
        Vendor(VendorLogicalAddress<'data>) = 0xFF,
    }
}

record! {
    pub struct AbsentAddress {
        _: 4,
    }
}

record! {
    pub struct MemoryLogicalAddress {
        _: 4,
        row: u32,
        column: u32,
        rank: u32,
        bank: u8,
        bank_group: u8,
        byte: u8,
        chip: u8,
        node: u16,
        card: u16,
        module: u16,
    }
}

record! {
    pub struct VendorLogicalAddress<'data> {
        _: 4,
        vendor: [u8; 4],
        format: u32,
        data: &'data [u8],
    }
}
