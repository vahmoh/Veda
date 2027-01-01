// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Idle states: how deeply processors and their clusters may rest, and what it costs.

use crate::device::processor::quantity::Quantity;
use crate::foundation::address::GenericAddress;
use crate::foundation::bits::bits;
use crate::foundation::error::{Error, Result};
use crate::foundation::text::Text;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::{Named, package};

package! {
    pub struct IdleStates<'data> {
        let count = states,
        states: Sequence<'data, IdleState> [count],
    }
}

package! {
    pub struct IdleState {
        register: GenericAddress,
        kind: u8,
        latency_microseconds: u32,
        milliwatts: Option<u32>,
    }
}

package! {
    pub struct ResidencyStates<'data> {
        _: u8 = 0,
        level: u64,
        let count = states,
        states: Sequence<'data, ResidencyState<'data>> [count],
    }
}

bits! {
    pub struct ResidencyFlags: u32 {
        is_enabled: bool = 0,
    }
}

package! {
    pub struct ResidencyState<'data> {
        minimum_residency_microseconds: u32,
        wake_latency_microseconds: u32,
        flags: ResidencyFlags,
        lost_context: u32,
        residency_counter_hertz: u32,
        deepest_parent_state: u32,
        entry: Quantity,
        residency_counter: Quantity,
        usage_counter: Quantity,
        name: Text<'data>,
    }
}

impl Quantity {
    pub fn compose(self, enclosing: Self) -> Result<Self> {
        let Self::Number(step) = enclosing else {
            return Ok(enclosing);
        };
        let advance = |start: u64| start.checked_add(step).ok_or(Error::ValueOutOfRange);
        match self {
            Self::Number(number) => advance(number).map(Self::Number),
            Self::Register(register) => Ok(Self::Register(GenericAddress {
                address: advance(register.address)?,
                ..register
            })),
        }
    }
}

package! {
    pub struct IdleDependencies<'data> {
        _: u8 = 0,
        states: Sequence<'data, Sequence<'data, Named<'data>>> [..],
    }
}

package! {
    pub struct IdleConstraints<'data> {
        revision: u32,
        pairs: Sequence<'data, IdleConstraint> [..],
    }
}

package! {
    pub struct IdleConstraint {
        device: u32,
        state: u32,
    }
}

interface! {
    Device {
        idle_states<'machine>() -> IdleStates<'machine> = b"_CST",
        residency_states<'machine>() -> ResidencyStates<'machine> = b"_LPI",
        idle_dependencies<'machine>() -> IdleDependencies<'machine> = b"_RDI",
        idle_constraints<'machine>() -> IdleConstraints<'machine> = b"_LPD",
    }
}
