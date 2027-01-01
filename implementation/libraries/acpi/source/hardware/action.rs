// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// What all tables of actions share: the register behind a step, and operations that take time.

use crate::foundation::address::GenericAddress;
use crate::foundation::error::{Error, Result};
use crate::foundation::platform::{MICROSECONDS_PER_MILLISECOND, Platform, wait};
use crate::hardware::register::Register;
use crate::table::diagnosis::action::Step;

const IS_BUSY: u64 = 1;
const SHORTEST_TIMEOUT: u64 = 1_000 * MICROSECONDS_PER_MILLISECOND;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Access {
    register: Register,
    mask: u64,
    is_preserved: bool,
}

impl Access {
    pub(crate) fn new(address: &GenericAddress, mask: u64, is_preserved: bool) -> Result<Self> {
        Ok(Self {
            register: Register::new(address)?,
            mask,
            is_preserved,
        })
    }

    pub(crate) fn of<Action, Instruction>(step: &Step<Action, Instruction>) -> Result<Self> {
        Self::new(&step.register, step.mask, step.flags.is_register_preserved)
    }

    pub(crate) fn read(self, platform: &mut dyn Platform) -> Result<u64> {
        Ok(self.register.read(platform)? & self.mask)
    }

    pub(crate) fn write(self, platform: &mut dyn Platform, value: u64) -> Result<()> {
        if self.is_preserved {
            self.register.update(platform, self.mask, value)
        } else {
            self.register.overwrite(platform, value & self.mask)
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Phases<Action> {
    pub(crate) timings: Action,
    pub(crate) execution: Action,
    pub(crate) progress: Action,
    pub(crate) status: Action,
}

impl<Action> Phases<Action> {
    pub(crate) fn complete(
        self,
        platform: &mut dyn Platform,
        perform: impl Fn(&mut dyn Platform, Action) -> Result<Option<u64>>,
    ) -> Result<u8>
    where
        Action: Copy,
    {
        let request = |platform: &mut dyn Platform, action| {
            perform(platform, action)?.ok_or(Error::Unsupported)
        };
        let timings = perform(platform, self.timings)?.unwrap_or_default();
        let timeout = timings.wrapping_shr(u32::BITS).max(SHORTEST_TIMEOUT);
        request(platform, self.execution)?;
        wait(platform, timeout, |platform| {
            Ok(request(platform, self.progress)? & IS_BUSY == 0)
        })?;
        Ok(request(platform, self.status)?.try_into()?)
    }
}
