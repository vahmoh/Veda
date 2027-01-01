// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The high precision event timer table (HPET).

use crate::foundation::address::GenericAddress;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct EventTimer {
        identity: EventTimerIdentity,
        address: GenericAddress,
        number: u8,
        minimum_tick: u16,
        protection: EventTimerProtection,
    }
}

impl Description<'_> for EventTimer {
    const SIGNATURE: [u8; 4] = *b"HPET";
    const REVISION: u8 = 1;
}

bits! {
    pub struct EventTimerIdentity: u32 {
        revision: u8 = 0..=7,
        last_comparator: u8 = 8..=12,
        is_wide: bool = 13,
        has_legacy_routing: bool = 15,
        vendor: u16 = 16..=31,
    }
}

bits! {
    pub struct EventTimerProtection: u8 {
        page: PageProtection = 0..=3,
        manufacturer: u8 = 4..=7,
    }
}

enumeration! {
    pub enum PageProtection: u8 {
        None = 0,
        Small = 1,
        Large = 2,
    }
}
