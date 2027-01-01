// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The firmware control structure in memory: where the machine wakes and what firmware offers.

use crate::foundation::error::{Error, Result};
use crate::foundation::platform::{Location, Platform, Width};
use crate::hardware::register::Register;
use crate::table::system::control::{ControlFeatures, WakingEnvironment};
use crate::table::system::fixed::FixedDescription;

const STRUCTURE_LENGTH: u64 = 64;
const LENGTH: u64 = 4;
const HARDWARE_SIGNATURE: u64 = 8;
const WAKING_VECTOR: u64 = 12;
const GLOBAL_LOCK: u64 = 16;
const FEATURES: u64 = 20;
const EXTENDED_WAKING_VECTOR: u64 = 24;
const VERSION: u64 = 32;
const ENVIRONMENT: u64 = 36;
const FIRST_WIDE_VERSION: u64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WakingVector {
    Real(u32),
    Protected(u64),
    Long(u64),
}

#[derive(Clone, Copy, Debug)]
pub struct ControlStructure {
    address: u64,
}

impl ControlStructure {
    pub fn new(description: &FixedDescription) -> Result<Self> {
        let address = description.control_structure_address();
        if address == 0 || address.checked_add(STRUCTURE_LENGTH).is_none() {
            return Err(Error::Unsupported);
        }
        Ok(Self { address })
    }

    #[must_use]
    pub const fn global_lock_address(self) -> u64 {
        self.address.wrapping_add(GLOBAL_LOCK)
    }

    pub fn hardware_signature(self, platform: &mut dyn Platform) -> Result<u32> {
        let signature = self.double_word(HARDWARE_SIGNATURE).read(platform)?;
        Ok(signature.try_into()?)
    }

    pub fn features(self, platform: &mut dyn Platform) -> Result<ControlFeatures> {
        let features = self.double_word(FEATURES).read(platform)?;
        Ok(ControlFeatures::from_bits(features.try_into()?))
    }

    pub fn set_waking_vector(
        self,
        platform: &mut dyn Platform,
        vector: WakingVector,
    ) -> Result<()> {
        let length = self.double_word(LENGTH).read(platform)?;
        let is_extended = length > VERSION;
        let version = if is_extended {
            self.register(VERSION, Width::Byte).read(platform)?
        } else {
            0
        };
        let (real, extended, is_wide) = match vector {
            WakingVector::Real(address) => (address, 0, false),
            WakingVector::Protected(address) => (0, address, false),
            WakingVector::Long(address) => (0, address, true),
        };
        let supports_long =
            version >= FIRST_WIDE_VERSION && self.features(platform)?.has_wide_waking_vector;
        if (extended != 0 && !is_extended) || (is_wide && !supports_long) {
            return Err(Error::Unsupported);
        }
        if version >= FIRST_WIDE_VERSION {
            let environment = WakingEnvironment { is_wide }.to_bits()?;
            self.double_word(ENVIRONMENT)
                .write(platform, environment.into())?;
        }
        if is_extended {
            self.register(EXTENDED_WAKING_VECTOR, Width::QuadWord)
                .write(platform, extended)?;
        }
        self.double_word(WAKING_VECTOR).write(platform, real.into())
    }

    const fn double_word(self, position: u64) -> Register {
        self.register(position, Width::DoubleWord)
    }

    const fn register(self, position: u64, width: Width) -> Register {
        let address = self.address.wrapping_add(position);
        Register::at(Location::Memory { address }, width)
    }
}
