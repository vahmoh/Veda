// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Power states: what a device may enter, what it can wake from, and how it changes.

use crate::device::platform::event::EventSource;
use crate::foundation::bits::enumeration;
use crate::foundation::error::{Error, Result};
use crate::foundation::name::Segment;
use crate::hardware::sleep::SystemState;
use crate::machine::host::Host;
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::{Named, package};
use crate::machine::state::Machine;

const INRUSH_CURRENT: Segment = Segment::literal(*b"_IRC");
const WAKE_CAPABILITY: Segment = Segment::literal(*b"_PRW");

enumeration! {
    pub enum PowerState: u8 {
        FullyOn = 0,
        LightSleep = 1,
        DeepSleep = 2,
        HotOff = 3,
        ColdOff = 4,
    }
}

impl PowerState {
    pub(crate) fn name(self, prefix: u8) -> Result<Segment> {
        let level = match self {
            Self::ColdOff => Self::HotOff.into(),
            Self::Unknown(_) => return Err(Error::ValueOutOfRange),
            _ => self.into(),
        };
        Segment::from_bytes([b'_', b'P', prefix, digit(level)])
    }
}

const fn digit(value: u8) -> u8 {
    b'0'.saturating_add(value)
}

package! {
    pub struct WakeCapability<'data> {
        source: EventSource<'data>,
        deepest_state: SystemState,
        resources: Sequence<'data, Named<'data>> [..],
    }
}

interface! {
    Device {
        power_state() -> PowerState = b"_PSC",
        deepest_configuration_state() -> PowerState = b"_DSC",
        set_enumeration_power(is_enumerating: bool) = b"_PSE",
        wake_capability<'machine>() -> WakeCapability<'machine> = b"_PRW",
        arm_wake(is_armed: bool, system_state: SystemState, power_state: PowerState) = b"_DSW",
        arm_plain_wake(is_armed: bool) = b"_PSW",
    }
}

impl Device {
    pub fn set_power_state(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        state: PowerState,
    ) -> Result<Option<()>> {
        machine.query(host, self.node(), state.name(b'S')?, &[])
    }

    pub fn shallowest_state(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        system_state: SystemState,
    ) -> Result<Option<PowerState>> {
        let name = Segment::from_bytes([b'_', b'S', digit(system_state.into()), b'D'])?;
        machine.query(host, self.node(), name, &[])
    }

    pub fn deepest_waking_state(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        system_state: SystemState,
    ) -> Result<Option<PowerState>> {
        let name = Segment::from_bytes([b'_', b'S', digit(system_state.into()), b'W'])?;
        machine.query(host, self.node(), name, &[])
    }

    #[must_use]
    pub fn can_wake(self, machine: &Machine<'_>) -> bool {
        machine.child(self.node(), WAKE_CAPABILITY).is_some()
    }

    #[must_use]
    pub fn has_inrush_current(self, machine: &Machine<'_>) -> bool {
        machine.child(self.node(), INRUSH_CURRENT).is_some()
    }
}
