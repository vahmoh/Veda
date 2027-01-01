// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Throttling states: reduced duty cycles for processors that get too hot.

use crate::device::processor::performance::ControlRegisters;
use crate::foundation::error::Result;
use crate::foundation::platform::Platform;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::package;

package! {
    pub struct ThrottlingState {
        percent: u32,
        milliwatts: u32,
        transition_microseconds: u32,
        control: u32,
        status: u32,
    }
}

impl ThrottlingState {
    pub fn enter(&self, platform: &mut dyn Platform, registers: &ControlRegisters) -> Result<()> {
        let confirmation = Some(self.status).filter(|status| *status != 0);
        let latency = self.transition_microseconds;
        registers.request(platform, self.control, confirmation, latency)
    }
}

interface! {
    Device {
        throttling_registers() -> ControlRegisters = b"_PTC",
        throttling_states<'machine>() -> Sequence<'machine, ThrottlingState> = b"_TSS",
        highest_throttling_state() -> u32 = b"_TPC",
        lowest_throttling_state() -> u32 = b"_TDL",
    }
}
