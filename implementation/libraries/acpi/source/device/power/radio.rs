// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Transmission power of radios: when people come close or radios disturb each other.

use crate::foundation::bits::enumeration;
use crate::machine::query::interface;

enumeration! {
    pub enum RadioNotification: u64 {
        ProximityChange = 0x80,
        LocalNetworkBluetoothInterference = 0x81,
        LocalNetworkCellularInterference = 0x86,
        BluetoothCellularInterference = 0x91,
    }
}

enumeration! {
    pub enum CalibrationReason: u8 {
        Proximity = 0,
        Interference = 1,
        BandChange = 2,
    }
}

interface! {
    pub struct RadioCalibrator {
        reason() -> CalibrationReason = b"_WPC",
        polling_tenths_of_seconds() -> u32 = b"_WPP",
    }
}
