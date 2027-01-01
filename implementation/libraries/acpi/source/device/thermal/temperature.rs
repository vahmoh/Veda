// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Temperatures in tenths of a kelvin, the unit of every thermal object.

use crate::foundation::bits::Bits;
use crate::foundation::error::Result;

const MILLIKELVINS_PER_UNIT: i64 = 100;
const FREEZING_MILLIKELVINS: i64 = 273_150;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Temperature(u32);

impl Temperature {
    #[must_use]
    pub const fn from_tenths_of_kelvin(value: u32) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn tenths_of_kelvin(self) -> u32 {
        self.0
    }

    pub fn from_millidegrees_celsius(value: i32) -> Result<Self> {
        let millikelvins = i64::from(value).saturating_add(FREEZING_MILLIKELVINS);
        let units = millikelvins.div_euclid(MILLIKELVINS_PER_UNIT);
        Ok(Self(units.try_into()?))
    }

    #[must_use]
    pub fn millidegrees_celsius(self) -> i64 {
        i64::from(self.0)
            .saturating_mul(MILLIKELVINS_PER_UNIT)
            .saturating_sub(FREEZING_MILLIKELVINS)
    }
}

impl Bits for Temperature {
    fn unpack(bits: u64) -> Self {
        Self(Bits::unpack(bits))
    }

    fn pack(self) -> Result<u64> {
        self.0.pack()
    }
}
