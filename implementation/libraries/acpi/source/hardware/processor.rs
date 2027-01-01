// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The register block of a processor: clock throttling and the entry into idle states.

use crate::foundation::error::{Error, Result};
use crate::foundation::platform::{Location, Platform, Width};
use crate::hardware::register::Register;
use crate::table::system::fixed::FixedDescription;

const SECOND_LEVEL: u64 = 4;
const THIRD_LEVEL: u64 = 5;
const THROTTLES: u32 = 1 << 4;
const LONGEST_SECOND_LATENCY: u16 = 100;
const LONGEST_THIRD_LATENCY: u16 = 1000;

#[derive(Clone, Copy, Debug)]
pub struct ProcessorBlock {
    address: Location,
    length: u16,
    duty: u32,
    has_second_level: bool,
    has_third_level: bool,
}

impl ProcessorBlock {
    pub fn new(description: &FixedDescription, address: u32, length: u16) -> Result<Self> {
        if address == 0 || length == 0 {
            return Err(Error::Unsupported);
        }
        let description = description.effective();
        Ok(Self {
            address: Location::Port {
                address: address.into(),
            },
            length,
            duty: locate_duty(
                description.duty_offset.into(),
                description.duty_width.into(),
            ),
            has_second_level: description.second_idle_latency <= LONGEST_SECOND_LATENCY,
            has_third_level: description.third_idle_latency <= LONGEST_THIRD_LATENCY,
        })
    }

    #[must_use]
    pub const fn duty_steps(&self) -> u32 {
        1_u32.wrapping_shl(self.duty.count_ones())
    }

    pub fn duty(&self, platform: &mut dyn Platform) -> Result<Option<u32>> {
        let control = self.control()?.read(platform)?;
        let control = u32::try_from(control)?;
        let duty = (control & self.duty).wrapping_shr(self.duty.trailing_zeros());
        Ok((control & THROTTLES != 0).then_some(duty))
    }

    pub fn throttle(&self, platform: &mut dyn Platform, duty: Option<u32>) -> Result<()> {
        let register = self.control()?;
        let Some(duty) = duty else {
            return register.update(platform, THROTTLES.into(), 0);
        };
        if duty == 0 || duty >= self.duty_steps() {
            return Err(Error::ValueOutOfRange);
        }
        let value = duty.wrapping_shl(self.duty.trailing_zeros());
        let mask = THROTTLES | self.duty;
        register.update(platform, mask.into(), value.into())?;
        register.update(platform, THROTTLES.into(), THROTTLES.into())
    }

    pub fn enter_second_level(&self, platform: &mut dyn Platform) -> Result<()> {
        self.enter(platform, SECOND_LEVEL, self.has_second_level)
    }

    pub fn enter_third_level(&self, platform: &mut dyn Platform) -> Result<()> {
        self.enter(platform, THIRD_LEVEL, self.has_third_level)
    }

    fn enter(&self, platform: &mut dyn Platform, position: u64, is_offered: bool) -> Result<()> {
        if !is_offered || position >= self.length.into() {
            return Err(Error::Unsupported);
        }
        let location = self.address.advanced(position);
        let register = Register::at(location.ok_or(Error::ValueOutOfRange)?, Width::Byte);
        register.read(platform).map(drop)
    }

    fn control(&self) -> Result<Register> {
        if self.duty == 0 || u64::from(self.length) < SECOND_LEVEL {
            return Err(Error::Unsupported);
        }
        Ok(Register::at(self.address, Width::DoubleWord))
    }
}

fn locate_duty(offset: u32, width: u32) -> u32 {
    let steps = 1_u32.checked_shl(width).unwrap_or_default();
    let mask = steps
        .wrapping_sub(1)
        .checked_shl(offset)
        .unwrap_or_default();
    let is_usable = mask.count_ones() == width && mask & THROTTLES == 0;
    if is_usable { mask } else { 0 }
}
