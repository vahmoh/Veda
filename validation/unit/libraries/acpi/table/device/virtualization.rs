// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the virtualization reporting table: blocks, memory ranges and device entries.

use acpi::foundation::address::PeripheralAddress;
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::device::virtualization::{
    DeviceAlias, DeviceEntry, DeviceSelection, DeviceSettings, ExtendedDeviceSelection,
    ExtendedDeviceSettings, ExtendedVirtualizationHardware, NamedDevice, SpecialDevice,
    SpecialDeviceKind, UniqueIdentifier, VirtualizationBlock, VirtualizationHardware,
    VirtualizationHardwareFlags, VirtualizationInformation, VirtualizationMemory,
    VirtualizationMemoryFlags, VirtualizationMessage, VirtualizationReport,
};

use crate::{assert_encoding, assert_table, codes, positions, refuse, seal, wire};

const DEVICE: PeripheralAddress = PeripheralAddress {
    function: 2,
    device: 0,
    bus: 1,
};

fn entries() -> [DeviceEntry<'static>; 15] {
    let selection = DeviceSelection {
        device: DEVICE,
        settings: DeviceSettings {
            passes_initialization: true,
            system_management: 3,
            passes_second_line: true,
            ..DeviceSettings::default()
        },
    };
    let settings = selection.settings;
    let extended = ExtendedDeviceSelection {
        device: DEVICE,
        settings,
        extended: ExtendedDeviceSettings {
            blocks_translated_requests: true,
        },
    };
    let alias = DeviceAlias {
        device: DEVICE,
        settings,
        source: DEVICE,
    };
    let named = NamedDevice {
        device: DEVICE,
        settings,
        hardware_identifier: *b"AMDI0040",
        compatible_identifier: [0; 8],
        unique_identifier: UniqueIdentifier::Absent(()),
    };
    [
        DeviceEntry::Padding(DeviceSelection::default()),
        DeviceEntry::All(selection),
        DeviceEntry::Select(selection),
        DeviceEntry::RangeStart(selection),
        DeviceEntry::RangeEnd(selection),
        DeviceEntry::WidePadding(ExtendedDeviceSelection::default()),
        DeviceEntry::AliasSelect(alias),
        DeviceEntry::AliasRangeStart(alias),
        DeviceEntry::ExtendedSelect(extended),
        DeviceEntry::ExtendedRangeStart(extended),
        DeviceEntry::Special(SpecialDevice {
            settings,
            handle: 0x20,
            source: DEVICE,
            kind: SpecialDeviceKind::InterruptController,
        }),
        DeviceEntry::Named(named),
        DeviceEntry::Named(NamedDevice {
            unique_identifier: UniqueIdentifier::Number(7),
            ..named
        }),
        DeviceEntry::Named(NamedDevice {
            unique_identifier: UniqueIdentifier::Text(b"\\_SB.X"),
            ..named
        }),
        DeviceEntry::Unknown {
            kind: 0x80,
            data: b"\x80fifteen more...",
        },
    ]
}

fn encoded_entries() -> Vec<u8> {
    wire![
        [0_u8, 0, 0, 0],
        [1_u8, 2, 1, 0xB1],
        [2_u8, 2, 1, 0xB1],
        [3_u8, 2, 1, 0xB1],
        [4_u8, 2, 1, 0xB1],
        [64_u8, 0, 0, 0, 0, 0, 0, 0],
        [66_u8, 2, 1, 0xB1, 0, 2, 1, 0],
        [67_u8, 2, 1, 0xB1, 0, 2, 1, 0],
        [70_u8, 2, 1, 0xB1, 0, 0, 0, 0x80],
        [71_u8, 2, 1, 0xB1, 0, 0, 0, 0x80],
        [72_u8, 0, 0, 0xB1, 0x20, 2, 1, 1],
        [240_u8, 2, 1, 0xB1],
        b"AMDI0040",
        [0_u8; 8],
        [0_u8, 0],
        [240_u8, 2, 1, 0xB1],
        b"AMDI0040",
        [0_u8; 8],
        [1_u8, 8],
        7_u64,
        [240_u8, 2, 1, 0xB1],
        b"AMDI0040",
        [0_u8; 8],
        [2_u8, 6],
        b"\\_SB.X",
        b"\x80fifteen more...",
    ]
}

#[test]
fn every_block_survives_the_trip() {
    let entries = entries();
    let memory = VirtualizationMemory {
        flags: VirtualizationMemoryFlags {
            is_identity_mapped: true,
            is_readable: true,
            is_writable: true,
            is_excluded: false,
        },
        device: DEVICE,
        last_device: PeripheralAddress::default(),
        segment: 1,
        address: 0x1000,
        length: 0x2000,
    };
    let extended = ExtendedVirtualizationHardware {
        flags: VirtualizationHardwareFlags {
            enables_link_tunnel: true,
            has_remote_caches: true,
            has_page_requests: true,
            ..VirtualizationHardwareFlags::default()
        },
        device: DEVICE,
        capability_offset: 0x40,
        address: 0xFD80_0000,
        segment: 0,
        message: VirtualizationMessage { number: 1, unit: 2 },
        attributes: 3,
        first_features: 4,
        second_features: 5,
        entries: List::default(),
    };
    let blocks = [
        VirtualizationBlock::Hardware(VirtualizationHardware {
            flags: VirtualizationHardwareFlags::default(),
            device: DEVICE,
            capability_offset: 0x40,
            address: 0xFD80_0000,
            segment: 0,
            message: VirtualizationMessage::default(),
            features: 6,
            entries: List::new(&entries),
        }),
        VirtualizationBlock::ExtendedHardware(extended),
        VirtualizationBlock::NamedHardware(extended),
        VirtualizationBlock::AllMemory(memory),
        VirtualizationBlock::DeviceMemory(memory),
        VirtualizationBlock::RangeMemory(memory),
    ];
    let inner = encoded_entries();
    let length = u16::try_from(inner.len() + 24).unwrap();
    let tail = wire![
        40_u16,
        0x0102_u16,
        0x40_u16,
        0xFD80_0000_u64,
        0_u16,
        0x0201_u16,
        3_u32,
        4_u64,
        5_u64,
    ];
    let range = wire![
        32_u16, 0x0102_u16, 0_u16, 1_u16, [0_u8; 6], 0x1000_u64, 0x2000_u64
    ];
    let content = wire![
        0x0043_3041_u32,
        0_u64,
        [0x10_u8, 0],
        length,
        0x0102_u16,
        0x40_u16,
        0xFD80_0000_u64,
        0_u16,
        0_u16,
        6_u32,
        inner,
        [0x11_u8, 0x91],
        tail.clone(),
        [0x40_u8, 0x91],
        tail,
        [0x20_u8, 7],
        range.clone(),
        [0x21_u8, 7],
        range.clone(),
        [0x22_u8, 7],
        range,
    ];
    let expected = VirtualizationReport {
        information: VirtualizationInformation {
            has_extended_features: true,
            asks_for_boot_protection: false,
            guest_address_size: 2,
            physical_address_size: 48,
            virtual_address_size: 6,
            reserves_translation_range: true,
        },
        blocks: List::new(&blocks),
    };
    assert_table(&expected, &seal(*b"IVRS", 2, &content));
}

#[test]
fn entries_have_exactly_the_length_of_their_kind() {
    for (kind, length) in [(5, 4), (0x7F, 8), (0x80, 16), (0xC0, 32), (0xEF, 32)] {
        let bytes: Vec<u8> = std::iter::once(kind)
            .chain(std::iter::repeat_n(0xFF, length - 1))
            .collect();
        let entry = DeviceEntry::Unknown {
            kind: kind.into(),
            data: &bytes,
        };
        assert_encoding(&entry, &bytes);
        for wrong in [length - 1, length + 1] {
            let data = &vec![0; wrong];
            let kind = kind.into();
            let outcome = refuse(&DeviceEntry::Unknown { kind, data });
            assert_eq!(outcome, Error::ValueOutOfRange);
        }
    }
    let short = DeviceEntry::Unknown {
        kind: 0xF1,
        data: &[0; 21],
    };
    assert_eq!(refuse(&short), Error::ValueOutOfRange);
    let long = DeviceEntry::Unknown {
        kind: 0xF1,
        data: &[0; 278],
    };
    assert_eq!(refuse(&long), Error::ValueOutOfRange);
}

#[test]
fn truncated_entries_end_their_list() {
    for bytes in [&[2_u8, 0, 0][..], &[240; 21], &[240; 100]] {
        let mut entries = List::<DeviceEntry<'_>>::from_reader(&Reader::new(bytes)).iter();
        let outcome = entries.next();
        assert!(matches!(outcome, Some(Err(Error::UnexpectedEnd { .. }))));
        assert_eq!(entries.next(), None);
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        SpecialDeviceKind: u8 {
            InterruptController = 1,
            EventTimer = 2,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        VirtualizationInformation {
            has_extended_features = 0,
            asks_for_boot_protection = 1,
            guest_address_size = 5..=7,
            physical_address_size = 8..=14,
            virtual_address_size = 15..=21,
            reserves_translation_range = 22,
        }
        VirtualizationHardwareFlags {
            enables_link_tunnel = 0,
            passes_posted_writes = 1,
            passes_responses = 2,
            is_isochronous = 3,
            has_remote_caches = 4,
            is_coherent = 5,
            has_prefetching = 6,
            has_page_requests = 7,
        }
        VirtualizationMessage {
            number = 0..=4,
            unit = 8..=12,
        }
        VirtualizationMemoryFlags {
            is_identity_mapped = 0,
            is_readable = 1,
            is_writable = 2,
            is_excluded = 3,
        }
        DeviceSettings {
            passes_initialization = 0,
            passes_external = 1,
            passes_non_maskable = 2,
            system_management = 4..=5,
            passes_first_line = 6,
            passes_second_line = 7,
        }
    }
}
