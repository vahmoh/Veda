// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The maximum system characteristics table (MSCT), the upper bounds of the platform.

use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::table::system::header::{Content, Description};

record! {
    pub struct MaximumCharacteristics<'data> in Content {
        let offset: u32 = at capacities,
        maximum_proximity_domain: u32,
        maximum_clock_domain: u32,
        maximum_address: u64,
        capacities: List<'data, ProximityCapacity>[at offset],
    }
}

impl<'data> Description<'data> for MaximumCharacteristics<'data> {
    const SIGNATURE: [u8; 4] = *b"MSCT";
    const REVISION: u8 = 1;
}

record! {
    pub struct ProximityCapacity in Span<u8, 1> {
        revision: u8 = 1,
        _: 1,
        first_domain: u32,
        last_domain: u32,
        processors: u32,
        memory: u64,
    }
}
