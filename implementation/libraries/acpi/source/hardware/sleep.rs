// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The way into every sleeping state and back, with all its methods and registers.

use crate::foundation::bits::enumeration;
use crate::foundation::error::{Error, Result};
use crate::foundation::name::Segment;
use crate::foundation::platform::{CacheExtent, MICROSECONDS_PER_MILLISECOND, wait};
use crate::hardware::event::{GeneralEvents, handle};
use crate::hardware::fixed::FixedHardware;
use crate::machine::host::Host;
use crate::machine::namespace::Node;
use crate::machine::object::Object;
use crate::machine::sequence::Sequence;
use crate::machine::state::Machine;

const TRANSITION_TIMEOUT: u64 = 10_000 * MICROSECONDS_PER_MILLISECOND;
const INDICATOR: &str = "\\_SI._SST";
const ANNOUNCE: Segment = Segment::literal(*b"_TTS");
const PREPARE: Segment = Segment::literal(*b"_PTS");
const WAKE: Segment = Segment::literal(*b"_WAK");

const LACKED_POWER: u64 = 1;
const WAS_TOO_HOT: u64 = 1 << 1;

enumeration! {
    pub enum SystemState: u8 {
        Working = 0,
        Standby = 1,
        DeepStandby = 2,
        Suspension = 3,
        Hibernation = 4,
        SoftOff = 5,
    }
}

impl SystemState {
    fn find(self, machine: &Machine<'_>) -> Option<Node> {
        let digit = b'0'.wrapping_add(self.into());
        let name = Segment::from_bytes([b'_', b'S', digit, b'_']).ok()?;
        let is_known = !matches!(self, Self::Unknown(_));
        machine.child(Node::ROOT, name).filter(|_| is_known)
    }

    const fn indicator(self) -> Indicator {
        match self {
            Self::Working => Indicator::Working,
            Self::Standby | Self::DeepStandby | Self::Suspension => Indicator::Sleeping,
            Self::Hibernation => Indicator::Hibernating,
            Self::SoftOff | Self::Unknown(_) => Indicator::Off,
        }
    }

    const fn keeps_memory(self) -> bool {
        matches!(self, Self::Standby | Self::DeepStandby | Self::Suspension)
    }
}

enumeration! {
    pub enum Indicator: u8 {
        Off = 0,
        Working = 1,
        Waking = 2,
        Sleeping = 3,
        Hibernating = 4,
    }
}

impl Indicator {
    pub fn show(self, machine: &mut Machine<'_>, host: &mut dyn Host) -> Result<()> {
        let method = machine.find(Node::ROOT, INDICATOR).ok();
        tell(machine, host, method, self.into())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WakeReport {
    pub lacked_power: bool,
    pub was_too_hot: bool,
    pub effective_state: Option<SystemState>,
}

impl WakeReport {
    fn new(object: &Object<'_>) -> Self {
        let (condition, state) = match object {
            Object::Integer(condition) => (*condition, 0),
            Object::Package(package) => {
                let mut values = package
                    .iter()
                    .map(|element| element.integer().unwrap_or_default());
                let mut next = || values.next().unwrap_or_default();
                (next(), next())
            }
            _ => (0, 0),
        };
        Self {
            lacked_power: condition & LACKED_POWER != 0,
            was_too_hot: condition & WAS_TOO_HOT != 0,
            effective_state: u8::try_from(state)
                .ok()
                .filter(|state| *state != 0)
                .map(SystemState::from),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Transition {
    state: SystemState,
    kinds: [u8; 2],
    working_kinds: Option<[u8; 2]>,
}

impl Transition {
    #[must_use]
    pub fn is_supported(machine: &Machine<'_>, state: SystemState) -> bool {
        state.find(machine).is_some()
    }

    pub fn announce(
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        state: SystemState,
    ) -> Result<()> {
        let method = machine.child(Node::ROOT, ANNOUNCE);
        tell(machine, host, method, state.into())
    }

    pub fn prepare(
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        state: SystemState,
    ) -> Result<Self> {
        let transition = Self {
            state,
            kinds: find_kinds(machine, host, state)?,
            working_kinds: find_kinds(machine, host, SystemState::Working).ok(),
        };
        let method = machine.child(Node::ROOT, PREPARE);
        tell(machine, host, method, state.into())?;
        state.indicator().show(machine, host)?;
        Ok(transition)
    }

    pub fn enter(
        &self,
        host: &mut dyn Host,
        hardware: &FixedHardware,
        events: &[GeneralEvents],
    ) -> Result<()> {
        hardware.clear_wake(host)?;
        for block in events {
            block.arm(host)?;
        }
        hardware.select_sleep(host, self.kinds)?;
        if self.state.keeps_memory() {
            host.flush(CacheExtent::Everything);
        }
        hardware.start_sleep(host, self.kinds)?;
        wait(host, TRANSITION_TIMEOUT, |platform| {
            hardware.has_woken(platform)
        })
    }

    pub fn leave(
        &self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        hardware: &FixedHardware,
        events: &[GeneralEvents],
    ) -> Result<WakeReport> {
        if let Some(kinds) = self.working_kinds.filter(|_| !hardware.is_reduced()) {
            hardware.select_sleep(host, kinds)?;
        }
        Indicator::Waking.show(machine, host)?;
        for block in events {
            block.restore(host)?;
        }
        let report = self.wake(machine, host);
        hardware.clear_wake(host)?;
        Indicator::Working.show(machine, host)?;
        report
    }

    fn wake(self, machine: &mut Machine<'_>, host: &mut dyn Host) -> Result<WakeReport> {
        let Some(method) = machine.child(Node::ROOT, WAKE) else {
            return Ok(WakeReport::default());
        };
        let state = Object::Integer(u8::from(self.state).into());
        let task = machine.spawn(method, &[state])?;
        let outcome = machine.complete(host, task);
        Ok(outcome.map_or_else(|_| WakeReport::default(), |object| WakeReport::new(&object)))
    }
}

fn find_kinds(
    machine: &mut Machine<'_>,
    host: &mut dyn Host,
    state: SystemState,
) -> Result<[u8; 2]> {
    let node = state.find(machine).ok_or(Error::Unsupported)?;
    let kinds: Sequence<'_, u64> = machine.evaluate(host, node, &[])?.read()?;
    let kind: u64 = kinds.get(0).ok_or(Error::IndexOutOfBounds)??;
    let [first, second, ..] = kind.to_le_bytes();
    let kind: u64 = kinds.get(1).unwrap_or_else(|| Ok(second.into()))?;
    let [second, ..] = kind.to_le_bytes();
    Ok([first, second])
}

fn tell(
    machine: &mut Machine<'_>,
    host: &mut dyn Host,
    method: Option<Node>,
    argument: u8,
) -> Result<()> {
    method.map_or(Ok(()), |method| {
        handle(machine, host, method, &[Object::Integer(argument.into())])
    })
}
