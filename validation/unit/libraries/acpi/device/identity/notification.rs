// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of common notifications: the values hosts receive and the ones nobody defined.

use acpi::device::identity::notification::{
    DeviceNotification, ErrorNotification, SystemNotification,
};

use crate::codes;

#[test]
fn notifications_have_names() {
    for (value, notification) in [
        (0x00, DeviceNotification::BusCheck),
        (0x01, DeviceNotification::DeviceCheck),
        (0x02, DeviceNotification::DeviceWake),
        (0x03, DeviceNotification::EjectionRequest),
        (0x04, DeviceNotification::LightDeviceCheck),
        (0x05, DeviceNotification::FrequencyMismatch),
        (0x06, DeviceNotification::BusModeMismatch),
        (0x07, DeviceNotification::PowerFault),
        (0x08, DeviceNotification::CapabilityCheck),
        (0x09, DeviceNotification::LocationCheck),
        (0x0A, DeviceNotification::Unknown(0x0A)),
        (0x0B, DeviceNotification::LocalityUpdate),
        (0x0C, DeviceNotification::ShutdownRequest),
        (0x0D, DeviceNotification::AffinityUpdate),
        (0x0E, DeviceNotification::MemoryAttributeUpdate),
        (0x0F, DeviceNotification::DisconnectRecovery),
        (u64::MAX, DeviceNotification::Unknown(u64::MAX)),
    ] {
        assert_eq!(DeviceNotification::from(value), notification);
        assert_eq!(u64::from(notification), value);
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        SystemNotification: u64 {
            ShutdownRequest = 0x81,
        }
        ErrorNotification: u64 {
            SourceCheck = 0x80,
        }
    }
}
