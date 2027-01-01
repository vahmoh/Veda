// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Performance states: pairs of frequency and power, and the registers that switch them.

use crate::foundation::address::GenericAddress;
use crate::foundation::bits::enumeration;
use crate::foundation::error::{Error, Result};
use crate::foundation::platform::{Platform, wait};
use crate::hardware::register::Register;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::package;

const PATIENCE: u64 = 1_000;

enumeration! {
    pub enum ProcessorNotification: u64 {
        PerformanceLimitChange = 0x80,
        IdleStateChange = 0x81,
        ThrottlingLimitChange = 0x82,
        GuaranteedPerformanceChange = 0x83,
        MinimumExcursion = 0x84,
        HighestPerformanceChange = 0x85,
    }
}

package! {
    pub struct ControlRegisters {
        control: GenericAddress,
        status: GenericAddress,
    }
}

impl ControlRegisters {
    pub(crate) fn request(
        &self,
        platform: &mut dyn Platform,
        command: u32,
        confirmation: Option<u32>,
        microseconds: u32,
    ) -> Result<()> {
        if self.control == GenericAddress::ABSENT {
            return Err(Error::Unsupported);
        }
        Register::new(&self.control)?.write(platform, command.into())?;
        let Some(confirmation) = confirmation else {
            return Ok(());
        };
        let status = Register::new(&self.status)?;
        let patience = PATIENCE.saturating_add(microseconds.into());
        wait(platform, patience, |platform| {
            let value = status.read(platform)? & u64::from(u32::MAX);
            Ok(value == u64::from(confirmation))
        })
    }
}

package! {
    pub struct PerformanceState {
        megahertz: u32,
        milliwatts: u32,
        transition_microseconds: u32,
        bus_master_microseconds: u32,
        control: u32,
        status: u32,
    }
}

impl PerformanceState {
    pub fn enter(&self, platform: &mut dyn Platform, registers: &ControlRegisters) -> Result<()> {
        let latency = self.transition_microseconds;
        registers.request(platform, self.control, Some(self.status), latency)
    }
}

interface! {
    Device {
        performance_registers() -> ControlRegisters = b"_PCT",
        performance_states<'machine>() -> Sequence<'machine, PerformanceState> = b"_PSS",
        highest_performance_state() -> u32 = b"_PPC",
        lowest_performance_state() -> u32 = b"_PDL",
        announce_processor_support(capabilities: &[u8]) = b"_PDC",
        error_polling_milliseconds() -> u32 = b"_PPE",
    }
}
