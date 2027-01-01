// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Power transitions: which device needs which power resource, and what is switched when.

use crate::device::power::resource::PowerResource;
use crate::device::power::state::PowerState;
use crate::foundation::error::{Error, Result};
use crate::hardware::sleep::SystemState;
use crate::machine::declaration::Declaration;
use crate::machine::host::Host;
use crate::machine::namespace::{Node, Walk};
use crate::machine::query::Device;
use crate::machine::sequence::Sequence;
use crate::machine::shape::Named;
use crate::machine::state::Machine;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    Operation,
    Enumeration,
    Wake,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Vacant,
    Settled,
    Requested,
    Acquired,
    Obsolete,
}

#[derive(Clone, Copy, Debug)]
pub struct PowerReference {
    device: Node,
    resource: Node,
    purpose: Purpose,
    stage: Stage,
    order: u16,
}

impl PowerReference {
    pub const VACANT: Self = Self {
        device: Node::ROOT,
        resource: Node::ROOT,
        purpose: Purpose::Operation,
        stage: Stage::Vacant,
        order: 0,
    };

    fn belongs_to(&self, device: Node, purpose: Purpose) -> bool {
        self.stage != Stage::Vacant && self.device == device && self.purpose == purpose
    }
}

impl Default for PowerReference {
    fn default() -> Self {
        Self::VACANT
    }
}

#[derive(Debug)]
pub struct PowerReferences<'memory> {
    references: &'memory mut [PowerReference],
}

impl<'memory> PowerReferences<'memory> {
    #[must_use]
    pub const fn new(references: &'memory mut [PowerReference]) -> Self {
        Self { references }
    }

    #[must_use]
    pub fn count(&self, resource: Node) -> usize {
        self.references
            .iter()
            .filter(|reference| reference.resource == resource)
            .filter(|reference| !matches!(reference.stage, Stage::Vacant | Stage::Requested))
            .count()
    }

    pub fn restore(&mut self, machine: &mut Machine<'_>, host: &mut dyn Host) -> Result<()> {
        self.advance(Stage::Settled, Stage::Requested);
        let mut outcome = Ok(());
        while let Some(resource) = self.next_to_turn_on() {
            let result = resource.ensure(machine, host, true);
            outcome = outcome.and(result);
        }
        self.advance(Stage::Acquired, Stage::Settled);
        outcome
    }

    pub fn turn_off_unused(&self, machine: &mut Machine<'_>, host: &mut dyn Host) -> Result<()> {
        let mut remaining = machine.limits().operations;
        let mut outcome = Ok(());
        let mut level = Some(u16::MAX);
        while let Some(current) = level {
            level = None;
            let mut walk = Walk::new(Node::ROOT);
            while let Some(node) = walk.next(machine) {
                remaining = remaining.checked_sub(1).ok_or(Error::OperationsExhausted)?;
                match order(machine, node) {
                    Ok(order) if order < current => level = level.max(Some(order)),
                    Ok(order) if order == current && self.count(node) == 0 => {
                        let resource = PowerResource::new(node);
                        let result = resource.ensure(machine, host, false);
                        outcome = outcome.and(result);
                    }
                    _ => {}
                }
            }
        }
        outcome
    }

    fn follow(
        &mut self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        requested: Result<()>,
    ) -> Result<()> {
        if let Err(error) = requested.and_then(|()| self.acquire(machine, host)) {
            self.advance(Stage::Requested, Stage::Vacant);
            self.advance(Stage::Obsolete, Stage::Settled);
            self.advance(Stage::Acquired, Stage::Obsolete);
            self.release(machine, host).unwrap_or_default();
            return Err(error);
        }
        self.advance(Stage::Acquired, Stage::Settled);
        self.release(machine, host)
    }

    fn request(
        &mut self,
        device: Node,
        purpose: Purpose,
        resources: Option<Sequence<'_, Named<'_>>>,
    ) -> Result<()> {
        for reference in &mut *self.references {
            if reference.belongs_to(device, purpose) {
                reference.stage = Stage::Obsolete;
            }
        }
        for resource in resources.unwrap_or_default() {
            let Named::Node(resource) = resource? else {
                return Err(Error::UnexpectedType);
            };
            let mut references = self.references.iter_mut();
            let known = references.find(|reference| {
                reference.resource == resource && reference.belongs_to(device, purpose)
            });
            match known {
                None => self.insert(device, purpose, resource)?,
                Some(reference) if reference.stage == Stage::Obsolete => {
                    reference.stage = Stage::Settled;
                }
                Some(_) => {}
            }
        }
        Ok(())
    }

    fn insert(&mut self, device: Node, purpose: Purpose, resource: Node) -> Result<()> {
        let mut references = self.references.iter_mut();
        let vacancy = references.find(|reference| reference.stage == Stage::Vacant);
        *vacancy.ok_or(Error::InsufficientSpace)? = PowerReference {
            device,
            resource,
            purpose,
            stage: Stage::Requested,
            order: 0,
        };
        Ok(())
    }

    fn acquire(&mut self, machine: &mut Machine<'_>, host: &mut dyn Host) -> Result<()> {
        for reference in &mut *self.references {
            if reference.stage == Stage::Requested {
                reference.order = order(machine, reference.resource)?;
            }
        }
        while let Some(resource) = self.next_to_turn_on() {
            resource.turn_on(machine, host)?;
        }
        Ok(())
    }

    fn release(&mut self, machine: &mut Machine<'_>, host: &mut dyn Host) -> Result<()> {
        let mut outcome = Ok(());
        while let Some(resource) = self.next_to_turn_off() {
            let result = resource.turn_off(machine, host).map(drop);
            outcome = outcome.and(result);
        }
        outcome
    }

    fn next_to_turn_on(&mut self) -> Option<PowerResource> {
        loop {
            let reference = self
                .references
                .iter_mut()
                .filter(|reference| reference.stage == Stage::Requested)
                .min_by_key(|reference| reference.order)?;
            reference.stage = Stage::Acquired;
            let resource = reference.resource;
            if self.count(resource) == 1 {
                return Some(PowerResource::new(resource));
            }
        }
    }

    fn next_to_turn_off(&mut self) -> Option<PowerResource> {
        loop {
            let reference = self
                .references
                .iter_mut()
                .filter(|reference| reference.stage == Stage::Obsolete)
                .max_by_key(|reference| reference.order)?;
            reference.stage = Stage::Vacant;
            let resource = reference.resource;
            if self.count(resource) == 0 {
                return Some(PowerResource::new(resource));
            }
        }
    }

    fn advance(&mut self, from: Stage, to: Stage) {
        for reference in &mut *self.references {
            if reference.stage == from {
                reference.stage = to;
            }
        }
    }
}

fn order(machine: &Machine<'_>, resource: Node) -> Result<u16> {
    match machine.declaration(resource)? {
        Declaration::PowerResource { order, .. } => Ok(order),
        _ => Err(Error::UnexpectedType),
    }
}

impl Device {
    pub fn change_power_state(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        references: &mut PowerReferences<'_>,
        previous: Option<PowerState>,
        next: PowerState,
    ) -> Result<()> {
        let is_rising = next == PowerState::FullyOn;
        let needs_method = match previous {
            None => true,
            Some(previous) if u8::from(next) < previous.into() && !is_rising => {
                return Err(Error::ValueOutOfRange);
            }
            Some(previous) => previous.name(b'S')? != next.name(b'S')?,
        };
        if needs_method && !is_rising {
            self.set_power_state(machine, host, next)?;
        }
        let resources = self.power_resources(machine, host, next)?;
        let requested = references.request(self.node(), Purpose::Operation, resources);
        references.follow(machine, host, requested)?;
        if needs_method && is_rising {
            self.set_power_state(machine, host, next)?;
        }
        Ok(())
    }

    pub fn enable_enumeration(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        references: &mut PowerReferences<'_>,
    ) -> Result<()> {
        let resources = self.enumeration_resources(machine, host)?;
        let requested = references.request(self.node(), Purpose::Enumeration, resources);
        references.follow(machine, host, requested)?;
        self.set_enumeration_power(machine, host, true).map(drop)
    }

    pub fn disable_enumeration(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        references: &mut PowerReferences<'_>,
    ) -> Result<()> {
        self.set_enumeration_power(machine, host, false)?;
        let requested = references.request(self.node(), Purpose::Enumeration, None);
        references.follow(machine, host, requested)
    }

    pub fn enable_wake(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        references: &mut PowerReferences<'_>,
        system_state: SystemState,
        power_state: PowerState,
    ) -> Result<()> {
        let capability = self.wake_capability(machine, host)?;
        let capability = capability.ok_or(Error::Unsupported)?;
        if u8::from(system_state) > capability.deepest_state.into() {
            return Err(Error::Unsupported);
        }
        let resources = Some(capability.resources);
        let requested = references.request(self.node(), Purpose::Wake, resources);
        references.follow(machine, host, requested)?;
        self.arm(machine, host, true, system_state, power_state)
    }

    pub fn disable_wake(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        references: &mut PowerReferences<'_>,
    ) -> Result<()> {
        let (system_state, power_state) = (SystemState::Working, PowerState::FullyOn);
        self.arm(machine, host, false, system_state, power_state)?;
        let requested = references.request(self.node(), Purpose::Wake, None);
        references.follow(machine, host, requested)
    }

    fn arm(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        is_armed: bool,
        system_state: SystemState,
        power_state: PowerState,
    ) -> Result<()> {
        let armed = self.arm_wake(machine, host, is_armed, system_state, power_state)?;
        if armed.is_none() {
            self.arm_plain_wake(machine, host, is_armed)?;
        }
        Ok(())
    }
}
