// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The power management timer: a counter of constant speed that no power saving can stop.

use crate::foundation::error::{Error, Result};
use crate::foundation::platform::{Platform, Width};
use crate::hardware::fixed::block;
use crate::hardware::register::Register;
use crate::table::system::fixed::FixedDescription;

pub const FREQUENCY: u64 = 3_579_545;

const TICKS_PER_SECOND: u64 = 10_000_000;
const NARROW_MASK: u32 = 0x00FF_FFFF;

#[derive(Clone, Copy, Debug)]
pub struct Timer {
    register: Register,
    mask: u32,
}

impl Timer {
    pub fn new(description: &FixedDescription) -> Result<Self> {
        let description = description.effective();
        let extended = description.extended.as_ref().map(|blocks| blocks.timer);
        let location = block(extended, description.timer_block);
        let mask = if description.features.has_wide_timer {
            u32::MAX
        } else {
            NARROW_MASK
        };
        Ok(Self {
            register: Register::at(location.ok_or(Error::Unsupported)?, Width::DoubleWord),
            mask,
        })
    }

    pub fn read(&self, platform: &mut dyn Platform) -> Result<u32> {
        let value = self.register.read(platform)?;
        Ok(u32::try_from(value & u64::from(self.mask))?)
    }

    #[must_use]
    pub const fn elapsed(&self, start: u32, end: u32) -> u32 {
        end.wrapping_sub(start) & self.mask
    }

    #[must_use]
    pub const fn duration(count: u64) -> u64 {
        let seconds = count.wrapping_div(FREQUENCY);
        let rest = count.wrapping_rem(FREQUENCY);
        let rest = rest.wrapping_mul(TICKS_PER_SECOND).wrapping_div(FREQUENCY);
        seconds
            .saturating_mul(TICKS_PER_SECOND)
            .saturating_add(rest)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Stopwatch {
    timer: Timer,
    last: u32,
    count: u64,
}

impl Stopwatch {
    pub fn start(timer: Timer, platform: &mut dyn Platform) -> Result<Self> {
        let last = timer.read(platform)?;
        Ok(Self {
            timer,
            last,
            count: 0,
        })
    }

    pub fn time(&mut self, platform: &mut dyn Platform) -> Result<u64> {
        let now = self.timer.read(platform)?;
        let elapsed = self.timer.elapsed(self.last, now);
        self.last = now;
        self.count = self.count.saturating_add(elapsed.into());
        Ok(Timer::duration(self.count))
    }
}
