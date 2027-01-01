// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the transmission power of radios: what changed, and how often to ask.

use acpi::device::power::radio::{CalibrationReason, RadioCalibrator, RadioNotification};

use crate::{answers, codes, name};

#[test]
fn radios_learn_why_they_are_calibrated() {
    answers! {
        RadioCalibrator, (name("_WPC", 2_u8), name("_WPP", 50_u8)),
        reason() => CalibrationReason::BandChange,
        polling_tenths_of_seconds() => 50,
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        RadioNotification: u64 {
            ProximityChange = 0x80,
            LocalNetworkBluetoothInterference = 0x81,
            LocalNetworkCellularInterference = 0x86,
            BluetoothCellularInterference = 0x91,
        }
        CalibrationReason: u8 {
            Proximity = 0,
            Interference = 1,
            BandChange = 2,
        }
    }
}
