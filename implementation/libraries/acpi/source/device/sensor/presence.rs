// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Presence sensors: whether somebody is in front of the machine.

use crate::foundation::bits::enumeration;
use crate::machine::query::interface;

enumeration! {
    pub enum PresenceNotification: u64 {
        PresenceChange = 0x80,
    }
}

enumeration! {
    pub enum Presence: u8 {
        Absent = 0x00,
        Present = 0x01,
        Undetermined = 0xFF,
    }
}

interface! {
    pub struct PresenceSensor {
        presence() -> Presence = b"_UPD",
        polling_tenths_of_seconds() -> u32 = b"_UPP",
    }
}
