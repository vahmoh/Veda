// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of management controllers: interface kinds and binary coded revisions.

use acpi::device::platform::management::{
    ManagementController, ManagementInterface, ManagementRevision,
};

use crate::{answers, codes, name, positions};

#[test]
fn management_controllers_name_their_interface() {
    answers! {
        ManagementController, (name("_IFT", 1_u8), name("_SRV", 0x0150_u16)),
        interface() => ManagementInterface::KeyboardController,
        revision() => ManagementRevision {
            minor: 0x50,
            major: 1,
        },
    }
    assert_eq!(u32::from(ManagementInterface::ManagementBus), 4);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        ManagementInterface: u32 {
            KeyboardController = 1,
            ManagementChip = 2,
            BlockTransfer = 3,
            ManagementBus = 4,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        ManagementRevision {
            minor = 0..=7,
            major = 8..=15,
        }
    }
}
