// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the secure devices table: devices with and without proof of their identity.

use acpi::foundation::address::PeripheralStep;
use acpi::foundation::list::List;
use acpi::foundation::text::Text;
use acpi::table::device::secure::{
    IdentityComponent, MemoryComponent, ProvenNamespaceDevice, SecureComponent, SecureDevice,
    SecureDeviceFlags, SecureDevices, SecureExpressDevice, SecureNamespaceDevice,
};

use crate::{assert_table, refuse, seal, wire};

const FLAGS: SecureDeviceFlags = SecureDeviceFlags {
    can_be_handed_off: true,
};

#[test]
fn every_device_survives_the_trip() {
    let path = [PeripheralStep {
        device: 0x14,
        function: 0,
    }];
    let components = [
        SecureComponent::Identity(IdentityComponent {
            hardware_revision: 1,
            has_hardware_revision: true,
            has_class: true,
            class: [2, 3, 4],
            hardware_identifier: Text::from("CAMERA"),
            subsystem_identifier: Text::from("SUB"),
        }),
        SecureComponent::Memory(MemoryComponent {
            address: 0x1000,
            length: 0x2000,
        }),
    ];
    let devices = [
        SecureDevice::Namespace(SecureNamespaceDevice {
            flags: FLAGS,
            path: Text::from("\\_SB.CAM"),
            vendor: b"private",
        }),
        SecureDevice::Express(SecureExpressDevice {
            flags: SecureDeviceFlags::default(),
            segment: 1,
            start_bus: 2,
            path: List::new(&path),
            vendor: &[],
        }),
        SecureDevice::ProvenNamespace(ProvenNamespaceDevice {
            flags: FLAGS,
            path: Text::from("CAM"),
            components: List::new(&components),
            vendor: b"own",
        }),
    ];
    let content = wire![
        [0_u8, 1],
        [28_u16, 12, 9, 21, 7].map(u16::to_le_bytes).concat(),
        b"\\_SB.CAM\0",
        b"private",
        [1_u8, 0],
        [18_u16, 1, 2, 16, 2, 0, 0].map(u16::to_le_bytes).concat(),
        [0x14_u8, 0],
        [0_u8, 3],
        [77_u16, 16, 4, 74, 3, 20, 54]
            .map(u16::to_le_bytes)
            .concat(),
        b"CAM\0",
        [0_u8, 0],
        [30_u16, 19, 7, 26, 4, 1].map(u16::to_le_bytes).concat(),
        [1_u8, 1, 2, 3, 4],
        b"CAMERA\0",
        b"SUB\0",
        [1_u8, 0, 24, 0, 0, 0, 0, 0],
        0x1000_u64,
        0x2000_u64,
        b"own",
    ];
    let expected = SecureDevices {
        devices: List::new(&devices),
    };
    assert_table(&expected, &seal(*b"SDEV", 1, &content));
}

#[test]
fn other_kinds_keep_their_flags() {
    let device = SecureDevice::Unknown {
        kind: 0x0202,
        data: &[0, 1, 0, 0, 5],
    };
    assert_eq!(crate::encode(&device), [2, 3, 5, 0, 5]);
    let wide = SecureDevice::Unknown {
        kind: 0x1_0000,
        data: &[0; 4],
    };
    assert_eq!(refuse(&wide), acpi::Error::ValueOutOfRange);
}
