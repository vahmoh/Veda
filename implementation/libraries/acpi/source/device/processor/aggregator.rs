// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The processor aggregator, through which the platform asks for some idle processors.

use crate::device::configuration::status::StatusEvent;
use crate::foundation::bits::{choice, enumeration};
use crate::foundation::error::Result;
use crate::machine::host::Host;
use crate::machine::query::{Device, interface};
use crate::machine::shape::package;
use crate::machine::state::Machine;

const UTILIZATION: u32 = 0x80;

enumeration! {
    pub enum AggregatorNotification: u64 {
        UtilizationRequest = 0x80,
    }
}

choice! {
    pub enum IdleOutcome {
        Success,
        NoAction,
    }
}

package! {
    pub struct IdleRequest {
        _: u8 = 1,
        processor_count: u32,
    }
}

interface! {
    pub struct ProcessorAggregator {
        idle_request() -> IdleRequest = b"_PUR",
    }
}

impl ProcessorAggregator {
    pub fn report_idle_processors(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        outcome: IdleOutcome,
        processor_count: u32,
    ) -> Result<Option<()>> {
        let event = StatusEvent::from(UTILIZATION);
        let status = (outcome == IdleOutcome::NoAction).into();
        let details = processor_count.to_le_bytes();
        Device::new(self.node()).report_outcome(machine, host, event, status, &details)
    }
}
