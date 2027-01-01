// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The memory mapped configuration table (MCFG), which locates configuration space.

use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::table::system::header::Description;

record! {
    pub struct ConfigurationSpaces<'data> {
        _: 8,
        spaces: List<'data, ConfigurationSpace>,
    }
}

impl<'data> Description<'data> for ConfigurationSpaces<'data> {
    const SIGNATURE: [u8; 4] = *b"MCFG";
    const REVISION: u8 = 1;
}

record! {
    pub struct ConfigurationSpace {
        address: u64,
        segment: u16,
        first_bus: u8,
        last_bus: u8,
        _: 4,
    }
}

impl ConfigurationSpace {
    #[must_use]
    pub const fn locate(&self, segment: u16, bus: u8, device: u8, function: u8) -> Option<u64> {
        if segment != self.segment
            || bus < self.first_bus
            || bus > self.last_bus
            || device > 0x1F
            || function > 7
        {
            return None;
        }
        let [low, high] = [device.wrapping_shl(3) | function, bus];
        let offset = u64::from_le_bytes([0, low, high, 0, 0, 0, 0, 0]);
        self.address.checked_add(offset.wrapping_shl(4))
    }
}
