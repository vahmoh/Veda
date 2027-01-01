// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The unified bus root table (UBRT) and the tables that it leads to.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{patch, size};
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::{Extent, Span, record};
use crate::foundation::slice::padded;
use crate::foundation::writer::Writer;
use crate::table::system::header::Description;

const CONTROLLERS_NAME: [u8; 16] = *b"ubc\0\0\0\0\0\0\0\0\0\0\0\0\0";
const TRANSLATION_NAME: [u8; 16] = *b"ummu\0\0\0\0\0\0\0\0\0\0\0\0";
const MEMORY_NAME: [u8; 16] = *b"ub_reserved_mem\0";
const LENGTH_POSITION: usize = 16;
const VACANCY_POSITION: usize = 24;
const CHECKSUM_POSITION: usize = 28;

record! {
    pub struct UnifiedBusRoot<'data> {
        let count: u32 = tables,
        tables: List<'data, UnifiedBusPointer>[count],
    }
}

impl<'data> Description<'data> for UnifiedBusRoot<'data> {
    const SIGNATURE: [u8; 4] = *b"UBRT";
    const REVISION: u8 = 1;
}

record! {
    pub struct UnifiedBusPointer {
        kind: UnifiedBusTableKind,
        _: 7,
        address: u64,
    }
}

enumeration! {
    pub enum UnifiedBusTableKind: u8 {
        Controllers = 0,
        Translation = 1,
        ReservedMemory = 2,
    }
}

#[derive(Debug)]
struct Protected;

impl Extent for Protected {
    fn open<'data>(reader: &mut Reader<'data>) -> Result<Reader<'data>> {
        let mut table = Span::<u32, LENGTH_POSITION>::open(reader)?;
        let mut header = table.clone();
        header.skip(VACANCY_POSITION)?;
        let vacancy = size(header.read::<u32>()?);
        let length = table.remaining().len().checked_sub(vacancy);
        let content = table.split(length.ok_or_else(|| table.invalid_structure())?)?;
        if sum(content.remaining()) == 0 {
            Ok(content)
        } else {
            Err(Error::ChecksumMismatch)
        }
    }

    fn leave<'data>(_: &mut Reader<'data>, _: Reader<'data>) {}

    fn write(writer: &mut Writer<'_>, write: impl Fn(&mut Writer<'_>) -> Result<()>) -> Result<()> {
        writer.nest(writer.position(), |writer| {
            write(writer)?;
            patch(writer, LENGTH_POSITION, &u32::try_from(writer.position())?)?;
            let sum = sum(writer.written());
            patch(writer, CHECKSUM_POSITION, &sum.wrapping_neg())
        })
    }
}

record! {
    pub struct UnifiedBusControllers<'data> in Protected {
        _: [u8; 16] where CONTROLLERS_NAME,
        _: 4,
        version: u8 = 1,
        _: 11,
        first_network_address: u32,
        last_network_address: u32,
        first_entity: u32,
        last_entity: u32,
        features: UnifiedBusFeatures,
        _: 3,
        mode: UnifiedBusMode,
        let count: u16 = controllers,
        controllers: List<'data, UnifiedBusController<'data>>[count],
    }
}

bits! {
    pub struct UnifiedBusFeatures: u8 {
        has_register_token: bool = 0,
        has_management_transport: bool = 1,
    }
}

enumeration! {
    pub enum UnifiedBusMode: u16 {
        Standalone = 0,
        SuperPod = 1,
    }
}

record! {
    pub struct UnifiedBusController<'data> {
        first_interrupt: u32,
        last_interrupt: u32,
        memory_address: u64,
        memory_size: u64,
        address_bits: u8,
        is_coherent: bool,
        translation_unit: u16,
        proximity_domain: u16,
        _: 2,
        queue_address: u64,
        queue_size: u64,
        queue_depth: u16,
        queue_interrupt: u16,
        queue_interrupt_flags: QueueInterruptFlags,
        _: 59,
        identifier: [u8; 16],
        vendor_data: &'data [u8][within 256],
    }
}

bits! {
    pub struct QueueInterruptFlags: u8 {
        is_edge_triggered: bool = 0,
        is_active_low: bool = 1,
    }
}

record! {
    pub struct UnifiedBusTranslation<'data> in Protected {
        _: [u8; 16] where TRANSLATION_NAME,
        _: 4,
        version: u8 = 1,
        _: 11,
        let count: u16 = units,
        _: 6,
        units: List<'data, UnifiedBusTranslationUnit<'data>>[count],
    }
}

record! {
    pub struct UnifiedBusTranslationUnit<'data> {
        address: u64,
        size: u64,
        _: 4,
        proximity_domain: u16,
        _: 2,
        performance_monitor_address: u64,
        performance_monitor_size: u64,
        _: 4,
        first_token: u32,
        last_token: u32,
        _: 26,
        vendor: u16,
        vendor_data: &'data [u8][within 80],
    }
}

record! {
    pub struct UnifiedBusReservedMemory<'data> in Protected {
        _: [u8; 16] where MEMORY_NAME,
        _: 4,
        version: u8 = 1,
        _: 11,
        let count: u16 = ranges,
        _: 6,
        ranges: List<'data, UnifiedBusMemoryRange>[count],
    }
}

record! {
    pub struct UnifiedBusMemoryRange {
        flags: UnifiedBusMemoryFlags,
        _: 7,
        address: u64,
        size: u64,
    }
}

bits! {
    pub struct UnifiedBusMemoryFlags: u8 {
        is_identity_mapped: bool = 0,
    }
}

fn sum(bytes: &[u8]) -> u32 {
    let words = bytes.chunks(4).map(padded).map(u32::from_le_bytes);
    words.fold(0, u32::wrapping_add)
}
