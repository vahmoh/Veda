// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The hardware watchdog, driven entirely by the actions its table describes.

use crate::foundation::error::{Error, Result};
use crate::foundation::list::List;
use crate::foundation::platform::Platform;
use crate::hardware::action::Access;
use crate::table::diagnosis::watchdog::{
    WatchdogAction, WatchdogActions, WatchdogOperation, WatchdogStep,
};

#[derive(Clone, Copy, Debug)]
pub struct Watchdog<'data> {
    steps: List<'data, WatchdogStep>,
    period: u32,
    minimum: u32,
    maximum: u32,
}

impl<'data> Watchdog<'data> {
    #[must_use]
    pub const fn new(table: &WatchdogActions<'data>) -> Self {
        Self {
            steps: table.steps,
            period: table.period_milliseconds,
            minimum: table.minimum_count,
            maximum: table.maximum_count,
        }
    }

    pub fn start(&self, platform: &mut dyn Platform) -> Result<()> {
        self.request(platform, WatchdogAction::SetRunning).map(drop)
    }

    pub fn stop(&self, platform: &mut dyn Platform) -> Result<()> {
        self.request(platform, WatchdogAction::SetStopped).map(drop)
    }

    pub fn is_running(&self, platform: &mut dyn Platform) -> Result<bool> {
        self.request(platform, WatchdogAction::QueryRunning)
            .map(|answer| answer != 0)
    }

    pub fn restart(&self, platform: &mut dyn Platform) -> Result<()> {
        self.request(platform, WatchdogAction::Reset).map(drop)
    }

    pub fn set_timeout(&self, platform: &mut dyn Platform, milliseconds: u64) -> Result<()> {
        let count = milliseconds
            .checked_div(self.period.into())
            .and_then(|count| u32::try_from(count).ok())
            .filter(|count| (self.minimum..=self.maximum).contains(count))
            .ok_or(Error::ValueOutOfRange)?;
        self.perform(platform, WatchdogAction::SetCountdown, count)?
            .map(drop)
            .ok_or(Error::Unsupported)
    }

    pub fn timeout(&self, platform: &mut dyn Platform) -> Result<u64> {
        let count = self.request(platform, WatchdogAction::QueryCountdown)?;
        Ok(u64::from(count).saturating_mul(self.period.into()))
    }

    pub fn remaining(&self, platform: &mut dyn Platform) -> Result<u64> {
        let count = self.request(platform, WatchdogAction::QueryCurrentCountdown)?;
        Ok(u64::from(count).saturating_mul(self.period.into()))
    }

    pub fn has_expired(&self, platform: &mut dyn Platform) -> Result<bool> {
        self.request(platform, WatchdogAction::QueryStatus)
            .map(|answer| answer != 0)
    }

    pub fn forget_expiry(&self, platform: &mut dyn Platform) -> Result<()> {
        self.request(platform, WatchdogAction::SetStatus).map(drop)
    }

    pub fn perform(
        &self,
        platform: &mut dyn Platform,
        action: WatchdogAction,
        input: u32,
    ) -> Result<Option<u32>> {
        let mut answer = 0;
        let mut has_steps = false;
        for step in &self.steps {
            let step = step?;
            if step.action != action {
                continue;
            }
            has_steps = true;
            let is_preserved = step.instruction.is_register_preserved;
            let access = Access::new(&step.register, step.mask.into(), is_preserved)?;
            match step.instruction.operation {
                WatchdogOperation::ReadValue => {
                    answer = (access.read(platform)? == u64::from(step.value)).into();
                }
                WatchdogOperation::ReadCountdown => {
                    answer = u32::try_from(access.read(platform)?)?;
                }
                WatchdogOperation::WriteValue => access.write(platform, step.value.into())?,
                WatchdogOperation::WriteCountdown => access.write(platform, input.into())?,
                WatchdogOperation::Unknown(_) => return Err(Error::InvalidInstruction),
            }
        }
        Ok(has_steps.then_some(answer))
    }

    fn request(&self, platform: &mut dyn Platform, action: WatchdogAction) -> Result<u32> {
        self.perform(platform, action, 0)?.ok_or(Error::Unsupported)
    }
}
