// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The virtualization reporting table (IVRS) of AMD translation hardware.

use crate::foundation::address::PeripheralAddress;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::patch;
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged, variants};
use crate::foundation::writer::Writer;
use crate::table::system::header::Description;

const SHORTEST_ENTRY: usize = 4;
const LENGTH_CLASS_SHIFT: u32 = 6;
const FIRST_NAMED_KIND: u8 = 240;
const NAMED_LENGTH: usize = 22;
const NAME_LENGTH_POSITION: usize = 21;

record! {
    pub struct VirtualizationReport<'data> {
        information: VirtualizationInformation,
        _: 8,
        blocks: List<'data, VirtualizationBlock<'data>>,
    }
}

impl<'data> Description<'data> for VirtualizationReport<'data> {
    const SIGNATURE: [u8; 4] = *b"IVRS";
    const REVISION: u8 = 2;
}

bits! {
    pub struct VirtualizationInformation: u32 {
        has_extended_features: bool = 0,
        asks_for_boot_protection: bool = 1,
        guest_address_size: u8 = 5..=7,
        physical_address_size: u8 = 8..=14,
        virtual_address_size: u8 = 15..=21,
        reserves_translation_range: bool = 22,
    }
}

tagged! {
    pub enum VirtualizationBlock<'data> in Frame<u8, 1, u16> {
        Hardware(VirtualizationHardware<'data>) = 0x10,
        ExtendedHardware(ExtendedVirtualizationHardware<'data>) = 0x11,
        NamedHardware(ExtendedVirtualizationHardware<'data>) = 0x40,
        AllMemory(VirtualizationMemory) = 0x20,
        DeviceMemory(VirtualizationMemory) = 0x21,
        RangeMemory(VirtualizationMemory) = 0x22,
    }
}

bits! {
    pub struct VirtualizationHardwareFlags: u8 {
        enables_link_tunnel: bool = 0,
        passes_posted_writes: bool = 1,
        passes_responses: bool = 2,
        is_isochronous: bool = 3,
        has_remote_caches: bool = 4,
        is_coherent: bool = 5,
        has_prefetching: bool = 6,
        has_page_requests: bool = 7,
    }
}

bits! {
    pub struct VirtualizationMessage: u16 {
        number: u8 = 0..=4,
        unit: u8 = 8..=12,
    }
}

record! {
    pub struct VirtualizationHardware<'data> {
        _: 1,
        flags: VirtualizationHardwareFlags,
        _: 2,
        device: PeripheralAddress,
        capability_offset: u16,
        address: u64,
        segment: u16,
        message: VirtualizationMessage,
        features: u32,
        entries: List<'data, DeviceEntry<'data>>,
    }
}

record! {
    pub struct ExtendedVirtualizationHardware<'data> {
        _: 1,
        flags: VirtualizationHardwareFlags,
        _: 2,
        device: PeripheralAddress,
        capability_offset: u16,
        address: u64,
        segment: u16,
        message: VirtualizationMessage,
        attributes: u32,
        first_features: u64,
        second_features: u64,
        entries: List<'data, DeviceEntry<'data>>,
    }
}

record! {
    pub struct VirtualizationMemory {
        _: 1,
        flags: VirtualizationMemoryFlags,
        _: 2,
        device: PeripheralAddress,
        last_device: PeripheralAddress,
        segment: u16,
        _: 6,
        address: u64,
        length: u64,
    }
}

bits! {
    pub struct VirtualizationMemoryFlags: u8 {
        is_identity_mapped: bool = 0,
        is_readable: bool = 1,
        is_writable: bool = 2,
        is_excluded: bool = 3,
    }
}

tagged! {
    pub enum DeviceEntry<'data> in EntryFrame {
        Padding(DeviceSelection) = 0,
        All(DeviceSelection) = 1,
        Select(DeviceSelection) = 2,
        RangeStart(DeviceSelection) = 3,
        RangeEnd(DeviceSelection) = 4,
        WidePadding(ExtendedDeviceSelection) = 64,
        AliasSelect(DeviceAlias) = 66,
        AliasRangeStart(DeviceAlias) = 67,
        ExtendedSelect(ExtendedDeviceSelection) = 70,
        ExtendedRangeStart(ExtendedDeviceSelection) = 71,
        Special(SpecialDevice) = 72,
        Named(NamedDevice<'data>) = 240,
    }
}

struct EntryFrame;

impl EntryFrame {
    fn open<'data>(reader: &mut Reader<'data>) -> Result<(u64, Reader<'data>)> {
        let kind: u8 = reader.clone().read()?;
        let length = if kind < FIRST_NAMED_KIND {
            Self::length(kind)
        } else {
            let mut ahead = reader.clone();
            ahead.skip(NAME_LENGTH_POSITION)?;
            usize::from(ahead.read::<u8>()?).saturating_add(NAMED_LENGTH)
        };
        Ok((kind.into(), reader.split(length)?))
    }

    fn close(writer: &mut Writer<'_>, start: usize, kind: u64) -> Result<()> {
        let kind = u8::try_from(kind)?;
        patch(writer, start, &kind)?;
        let length = writer.position().saturating_sub(start);
        if kind < FIRST_NAMED_KIND {
            return if length == Self::length(kind) {
                Ok(())
            } else {
                Err(Error::ValueOutOfRange)
            };
        }
        let name = length.checked_sub(NAMED_LENGTH);
        let name = u8::try_from(name.ok_or(Error::ValueOutOfRange)?)?;
        patch(writer, start.saturating_add(NAME_LENGTH_POSITION), &name)
    }

    fn length(kind: u8) -> usize {
        SHORTEST_ENTRY.wrapping_shl(kind.wrapping_shr(LENGTH_CLASS_SHIFT).into())
    }
}

bits! {
    pub struct DeviceSettings: u8 {
        passes_initialization: bool = 0,
        passes_external: bool = 1,
        passes_non_maskable: bool = 2,
        system_management: u8 = 4..=5,
        passes_first_line: bool = 6,
        passes_second_line: bool = 7,
    }
}

record! {
    pub struct DeviceSelection {
        _: 1,
        device: PeripheralAddress,
        settings: DeviceSettings,
    }
}

record! {
    pub struct ExtendedDeviceSelection {
        _: 1,
        device: PeripheralAddress,
        settings: DeviceSettings,
        extended: ExtendedDeviceSettings,
    }
}

bits! {
    pub struct ExtendedDeviceSettings: u32 {
        blocks_translated_requests: bool = 31,
    }
}

record! {
    pub struct DeviceAlias {
        _: 1,
        device: PeripheralAddress,
        settings: DeviceSettings,
        _: 1,
        source: PeripheralAddress,
        _: 1,
    }
}

record! {
    pub struct SpecialDevice {
        _: 3,
        settings: DeviceSettings,
        handle: u8,
        source: PeripheralAddress,
        kind: SpecialDeviceKind,
    }
}

enumeration! {
    pub enum SpecialDeviceKind: u8 {
        InterruptController = 1,
        EventTimer = 2,
    }
}

record! {
    pub struct NamedDevice<'data> {
        _: 1,
        device: PeripheralAddress,
        settings: DeviceSettings,
        hardware_identifier: [u8; 8],
        compatible_identifier: [u8; 8],
        let kind: u8 = unique_identifier,
        _: 1,
        unique_identifier: UniqueIdentifier<'data>[kind],
    }
}

variants! {
    pub enum UniqueIdentifier<'data> {
        Absent(()) = 0,
        Number(u64) = 1,
        Text(&'data [u8]) = 2,
    }
}
