// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the direct memory access remapping table: every structure and the scopes of devices.

use acpi::foundation::address::PeripheralStep;
use acpi::foundation::list::List;
use acpi::foundation::text::Text;
use acpi::table::device::remapping::{
    DeviceScope, DeviceScopeKind, MemoryRemapping, MemoryRemappingFlags, RegisterSetSize,
    RemappingAffinity, RemappingHardware, RemappingHardwareFlags, RemappingIntegratedDevices,
    RemappingNamespaceDevice, RemappingReservedMemory, RemappingRootPortFlags, RemappingRootPorts,
    RemappingStructure, RemappingTranslationCacheFlags, RemappingTranslationCaches,
};

use crate::{assert_table, codes, positions, seal, wire};

#[test]
fn every_structure_survives_the_trip() {
    let path = [
        PeripheralStep {
            device: 0x1C,
            function: 4,
        },
        PeripheralStep {
            device: 0,
            function: 1,
        },
    ];
    let scopes = [
        DeviceScope {
            kind: DeviceScopeKind::Endpoint,
            flags: 0,
            identifier: 0,
            start_bus: 0,
            path: List::new(&path),
        },
        DeviceScope {
            kind: DeviceScopeKind::InterruptController,
            flags: 1,
            identifier: 2,
            start_bus: 0xF0,
            path: List::new(&path[..1]),
        },
    ];
    let structures = [
        RemappingStructure::Hardware(RemappingHardware {
            flags: RemappingHardwareFlags { includes_all: true },
            size: RegisterSetSize { page_exponent: 1 },
            segment: 0,
            address: 0xFED9_0000,
            scopes: List::new(&scopes),
        }),
        RemappingStructure::ReservedMemory(RemappingReservedMemory {
            segment: 0,
            first_address: 0x7B80_0000,
            last_address: 0x7FFF_FFFF,
            scopes: List::new(&scopes[..1]),
        }),
        RemappingStructure::RootPorts(RemappingRootPorts {
            flags: RemappingRootPortFlags { includes_all: true },
            segment: 1,
            scopes: List::default(),
        }),
        RemappingStructure::Affinity(RemappingAffinity {
            address: 0xFED9_0000,
            domain: 1,
        }),
        RemappingStructure::NamespaceDevice(RemappingNamespaceDevice {
            number: 1,
            path: Text::from("\\_SB.I2C0"),
        }),
        RemappingStructure::TranslationCaches(RemappingTranslationCaches {
            flags: RemappingTranslationCacheFlags { is_required: true },
            segment: 2,
            scopes: List::default(),
        }),
        RemappingStructure::IntegratedDevices(RemappingIntegratedDevices {
            segment: 3,
            scopes: List::default(),
        }),
    ];
    let content = wire![
        [38_u8, 5],
        [0_u8; 10],
        [0_u16, 34].map(u16::to_le_bytes).concat(),
        [1_u8, 1, 0, 0],
        0xFED9_0000_u64,
        [1_u8, 10, 0, 0, 0, 0, 0x1C, 4, 0, 1],
        [3_u8, 8, 1, 0, 2, 0xF0, 0x1C, 4],
        [1_u16, 34, 0, 0].map(u16::to_le_bytes).concat(),
        0x7B80_0000_u64,
        0x7FFF_FFFF_u64,
        [1_u8, 10, 0, 0, 0, 0, 0x1C, 4, 0, 1],
        [2_u16, 8, 1, 1].map(u16::to_le_bytes).concat(),
        [3_u16, 20, 0, 0].map(u16::to_le_bytes).concat(),
        0xFED9_0000_u64,
        1_u32,
        [4_u16, 18].map(u16::to_le_bytes).concat(),
        [0_u8, 0, 0, 1],
        b"\\_SB.I2C0\0",
        [5_u16, 8, 1, 2].map(u16::to_le_bytes).concat(),
        [6_u16, 8, 0, 3].map(u16::to_le_bytes).concat(),
    ];
    let expected = MemoryRemapping {
        last_address_bit: 38,
        flags: MemoryRemappingFlags {
            remaps_interrupts: true,
            refuses_extended_controllers: false,
            asks_for_boot_protection: true,
        },
        structures: List::new(&structures),
    };
    assert_table(&expected, &seal(*b"DMAR", 1, &content));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        DeviceScopeKind: u8 {
            Endpoint = 1,
            Bridge = 2,
            InterruptController = 3,
            EventTimer = 4,
            NamespaceDevice = 5,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        RegisterSetSize {
            page_exponent = 0..=3,
        }
    }
}
