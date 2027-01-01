// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Notifications every device may send, and those of the system and its error device.

use crate::foundation::bits::enumeration;

enumeration! {
    pub enum DeviceNotification: u64 {
        BusCheck = 0x00,
        DeviceCheck = 0x01,
        DeviceWake = 0x02,
        EjectionRequest = 0x03,
        LightDeviceCheck = 0x04,
        FrequencyMismatch = 0x05,
        BusModeMismatch = 0x06,
        PowerFault = 0x07,
        CapabilityCheck = 0x08,
        LocationCheck = 0x09,
        LocalityUpdate = 0x0B,
        ShutdownRequest = 0x0C,
        AffinityUpdate = 0x0D,
        MemoryAttributeUpdate = 0x0E,
        DisconnectRecovery = 0x0F,
    }
}

enumeration! {
    pub enum SystemNotification: u64 {
        ShutdownRequest = 0x81,
    }
}

enumeration! {
    pub enum ErrorNotification: u64 {
        SourceCheck = 0x80,
    }
}
