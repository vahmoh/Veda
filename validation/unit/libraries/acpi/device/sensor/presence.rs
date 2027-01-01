// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of user presence sensors: what they see and how often to ask.

use acpi::device::sensor::presence::{Presence, PresenceNotification, PresenceSensor};

use crate::{answers, codes, name};

#[test]
fn sensors_see_somebody_or_nobody() {
    answers! {
        PresenceSensor, (name("_UPD", 1_u8), name("_UPP", 5_u8)),
        presence() => Presence::Present,
        polling_tenths_of_seconds() => 5,
    }
    for (code, presence) in [
        (0_u32, Presence::Absent),
        (0xFF, Presence::Undetermined),
        (u32::MAX, Presence::Undetermined),
        (2, Presence::Unknown(2)),
    ] {
        answers! {
            PresenceSensor, name("_UPD", code),
            presence() => presence,
        }
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        PresenceNotification: u64 {
            PresenceChange = 0x80,
        }
        Presence: u8 {
            Absent = 0x00,
            Present = 0x01,
            Undetermined = 0xFF,
        }
    }
}
