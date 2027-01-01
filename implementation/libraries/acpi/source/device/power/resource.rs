// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Power resources: the switches of power planes and clocks, and what each device needs.

use crate::device::power::state::PowerState;
use crate::foundation::error::Result;
use crate::machine::host::Host;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::Named;
use crate::machine::state::Machine;

interface! {
    pub struct PowerResource {
        is_on() -> bool = b"_STA",
        turn_on() = b"_ON_",
        turn_off() = b"_OFF",
        reset() = b"_RST",
    }
}

impl PowerResource {
    pub fn ensure(self, machine: &mut Machine<'_>, host: &mut dyn Host, is_on: bool) -> Result<()> {
        if self.is_on(machine, host)? == Some(is_on) {
            return Ok(());
        }
        if is_on {
            self.turn_on(machine, host)?;
        } else {
            self.turn_off(machine, host)?;
        }
        Ok(())
    }
}

interface! {
    Device {
        enumeration_resources<'machine>() -> Sequence<'machine, Named<'machine>> = b"_PRE",
        reset_resource<'machine>() -> Sequence<'machine, Named<'machine>> = b"_PRR",
        reset() = b"_RST",
    }
}

impl Device {
    pub fn power_resources<'machine>(
        self,
        machine: &'machine mut Machine<'_>,
        host: &mut dyn Host,
        state: PowerState,
    ) -> Result<Option<Sequence<'machine, Named<'machine>>>> {
        if state == PowerState::ColdOff {
            return Ok(None);
        }
        machine.query(host, self.node(), state.name(b'R')?, &[])
    }
}
