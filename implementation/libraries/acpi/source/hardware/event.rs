// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// General-purpose events: the register blocks that signal them and the methods that handle them.

use crate::foundation::address::GenericAddress;
use crate::foundation::error::{Error, Result};
use crate::foundation::name::Segment;
use crate::foundation::platform::{Location, Platform, Width};
use crate::hardware::fixed::block;
use crate::hardware::register::Register;
use crate::machine::host::Host;
use crate::machine::namespace::Node;
use crate::machine::object::Object;
use crate::machine::state::Machine;
use crate::resource::interrupt::Trigger;
use crate::table::system::fixed::{ExtendedBlocks, FixedDescription};

const EVENTS_PER_GROUP: u16 = 8;
const GROUPS: usize = 32;
const NAMESPACE: &str = "\\_GPE";
const IDLE_MARKER: u8 = b'I';

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct EventSet([u8; GROUPS]);

impl EventSet {
    pub const EMPTY: Self = Self([0; GROUPS]);

    #[must_use]
    pub fn contains(&self, event: u8) -> bool {
        self.group(event.into()) & 1 != 0
    }

    pub fn insert(&mut self, event: u8) {
        self.insert_group(event.into(), 1);
    }

    pub fn remove(&mut self, event: u8) {
        if let Some(group) = self.0.get_mut(usize::from(event / 8)) {
            *group &= !1_u8.wrapping_shl(u32::from(event % 8));
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::EMPTY
    }

    pub fn iter(&self) -> impl Iterator<Item = u8> + use<> {
        let events = *self;
        (0..=u8::MAX).filter(move |event| events.contains(*event))
    }

    fn group(&self, first: u16) -> u8 {
        let position = usize::from(first / EVENTS_PER_GROUP);
        let read = |position| self.0.get(position).copied().unwrap_or_default();
        let pair = u16::from_le_bytes([read(position), read(position.saturating_add(1))]);
        let [group, _] = pair
            .wrapping_shr(u32::from(first % EVENTS_PER_GROUP))
            .to_le_bytes();
        group
    }

    fn insert_group(&mut self, first: u16, group: u8) {
        let position = usize::from(first / EVENTS_PER_GROUP);
        let pair = u16::from(group).wrapping_shl(u32::from(first % EVENTS_PER_GROUP));
        for (target, bits) in self.0.iter_mut().skip(position).zip(pair.to_le_bytes()) {
            *target |= bits;
        }
    }
}

impl FromIterator<u8> for EventSet {
    fn from_iter<Events: IntoIterator<Item = u8>>(events: Events) -> Self {
        let mut set = Self::EMPTY;
        events.into_iter().for_each(|event| set.insert(event));
        set
    }
}

#[derive(Clone, Copy, Debug)]
struct EventBlock {
    location: Location,
    half: u8,
    first: u8,
}

impl EventBlock {
    fn new(location: Option<Location>, length: u8, first: u8) -> Option<Self> {
        let half = length / 2;
        let location = location?;
        location.advanced(length.into())?;
        (half != 0).then_some(Self {
            location,
            half,
            first,
        })
    }

    fn registers(self) -> impl Iterator<Item = Group> {
        (0..self.half).filter_map(move |position| {
            let first = u16::from(position).saturating_mul(EVENTS_PER_GROUP);
            let status = self.location.advanced(position.into())?;
            Some(Group {
                first: first.saturating_add(self.first.into()),
                status: Register::at(status, Width::Byte),
                enable: Register::at(status.advanced(self.half.into())?, Width::Byte),
            })
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Group {
    first: u16,
    status: Register,
    enable: Register,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handler {
    pub method: Node,
    pub trigger: Trigger,
}

#[derive(Clone, Debug)]
pub struct GeneralEvents {
    scope: Node,
    blocks: [Option<EventBlock>; 2],
    enabled: EventSet,
    waking: EventSet,
    pending: EventSet,
    idle: Option<EventSet>,
}

impl GeneralEvents {
    pub fn new(description: &FixedDescription, machine: &Machine<'_>) -> Result<Self> {
        let description = description.effective();
        let locate = |choose: fn(&ExtendedBlocks) -> GenericAddress, legacy: u32| {
            block(description.extended.as_ref().map(choose), legacy)
        };
        let first = locate(
            |blocks| blocks.first_general,
            description.first_general_block,
        );
        let second = locate(
            |blocks| blocks.second_general,
            description.second_general_block,
        );
        let blocks = [
            EventBlock::new(first, description.first_general_length, 0),
            EventBlock::new(
                second,
                description.second_general_length,
                description.second_general_base,
            ),
        ];
        Ok(Self::with(machine.find(Node::ROOT, NAMESPACE)?, blocks))
    }

    pub fn of_device(device: Node, location: Location, length: u8) -> Result<Self> {
        let block = EventBlock::new(Some(location), length, 0);
        let block = block.ok_or(Error::InvalidStructure { position: 0 })?;
        Ok(Self::with(device, [Some(block), None]))
    }

    const fn with(scope: Node, blocks: [Option<EventBlock>; 2]) -> Self {
        Self {
            scope,
            blocks,
            enabled: EventSet::EMPTY,
            waking: EventSet::EMPTY,
            pending: EventSet::EMPTY,
            idle: None,
        }
    }

    #[must_use]
    pub const fn enabled(&self) -> EventSet {
        self.enabled
    }

    #[must_use]
    pub const fn waking(&self) -> EventSet {
        self.waking
    }

    #[must_use]
    pub const fn pending(&self) -> EventSet {
        self.pending
    }

    #[must_use]
    pub fn handler(&self, machine: &Machine<'_>, event: u8) -> Option<Handler> {
        find_handler(machine, self.scope, event)
    }

    pub fn initialize(&mut self, machine: &Machine<'_>, platform: &mut dyn Platform) -> Result<()> {
        self.pending = EventSet::EMPTY;
        self.enabled = EventSet::EMPTY;
        self.idle = None;
        self.apply(platform, true)?;
        self.enabled = self
            .groups()
            .flat_map(|group| (group.first..).take(EVENTS_PER_GROUP.into()))
            .filter_map(|event| u8::try_from(event).ok())
            .filter(|event| !self.waking.contains(*event))
            .filter(|event| self.handler(machine, *event).is_some())
            .collect();
        self.apply(platform, false)
    }

    pub fn enable(&mut self, platform: &mut dyn Platform, event: u8) -> Result<()> {
        self.enabled.insert(event);
        self.apply_group(platform, event)
    }

    pub fn disable(&mut self, platform: &mut dyn Platform, event: u8) -> Result<()> {
        self.enabled.remove(event);
        self.apply_group(platform, event)
    }

    pub fn allow_waking(&mut self, event: u8) {
        self.waking.insert(event);
    }

    pub fn forbid_waking(&mut self, event: u8) {
        self.waking.remove(event);
    }

    pub fn arm(&self, platform: &mut dyn Platform) -> Result<()> {
        for group in self.groups() {
            group.enable.write(platform, 0)?;
            group.status.write(platform, u64::MAX)?;
            let waking = self.waking.group(group.first);
            group.enable.write(platform, waking.into())?;
        }
        Ok(())
    }

    pub fn restore(&self, platform: &mut dyn Platform) -> Result<()> {
        self.apply(platform, false)
    }

    pub fn enter_idle(&mut self, machine: &Machine<'_>, platform: &mut dyn Platform) -> Result<()> {
        let needed = self.enabled.iter().filter(|event| {
            let marker = Segment::numbered(IDLE_MARKER, *event);
            machine.child(self.scope, marker).is_some()
        });
        self.idle = Some(self.waking.iter().chain(needed).collect());
        self.apply(platform, false)
    }

    pub fn leave_idle(&mut self, platform: &mut dyn Platform) -> Result<()> {
        self.idle = None;
        self.apply(platform, false)
    }

    pub fn signaled(&self, platform: &mut dyn Platform) -> Result<EventSet> {
        let mut signaled = EventSet::EMPTY;
        for group in self.groups() {
            let [status, ..] = group.status.read(platform)?.to_le_bytes();
            signaled.insert_group(group.first, status);
        }
        Ok(signaled)
    }

    pub fn take(&mut self, platform: &mut dyn Platform) -> Result<EventSet> {
        let mut taken = EventSet::EMPTY;
        for group in self.groups() {
            let enabled = self.effective(group.first);
            if enabled == 0 {
                continue;
            }
            let [status, ..] = group.status.read(platform)?.to_le_bytes();
            let active = status & enabled;
            if active != 0 {
                let remaining = enabled & !active;
                group.enable.write(platform, remaining.into())?;
                self.pending.insert_group(group.first, active);
                taken.insert_group(group.first, active);
            }
        }
        Ok(taken)
    }

    pub fn acknowledge(&self, platform: &mut dyn Platform, event: u8) -> Result<()> {
        let (group, mask) = self.find(event)?;
        group.status.write(platform, mask)
    }

    pub fn finish(&mut self, platform: &mut dyn Platform, event: u8) -> Result<()> {
        self.pending.remove(event);
        self.apply_group(platform, event)
    }

    pub fn service(&mut self, machine: &mut Machine<'_>, host: &mut dyn Host) -> Result<()> {
        let mut outcome = Ok(());
        for event in self.take(host)?.iter() {
            let Some(handler) = self.handler(machine, event) else {
                continue;
            };
            if handler.trigger == Trigger::Edge {
                self.acknowledge(host, event)?;
            }
            let result = handle(machine, host, handler.method, &[]);
            outcome = outcome.and(result);
            if handler.trigger == Trigger::Level {
                self.acknowledge(host, event)?;
            }
            self.finish(host, event)?;
        }
        outcome
    }

    fn effective(&self, first: u16) -> u8 {
        self.idle.unwrap_or(self.enabled).group(first) & !self.pending.group(first)
    }

    fn groups(&self) -> impl Iterator<Item = Group> + use<> {
        let blocks = self.blocks;
        blocks.into_iter().flatten().flat_map(EventBlock::registers)
    }

    fn find(&self, event: u8) -> Result<(Group, u64)> {
        let event = u16::from(event);
        self.groups()
            .find_map(|group| {
                let distance = event.checked_sub(group.first)?;
                let mask = 1_u64.wrapping_shl(distance.into());
                (distance < EVENTS_PER_GROUP).then_some((group, mask))
            })
            .ok_or(Error::IndexOutOfBounds)
    }

    fn apply_group(&self, platform: &mut dyn Platform, event: u8) -> Result<()> {
        let (group, _) = self.find(event)?;
        group
            .enable
            .write(platform, self.effective(group.first).into())
    }

    fn apply(&self, platform: &mut dyn Platform, clears: bool) -> Result<()> {
        for group in self.groups() {
            group
                .enable
                .write(platform, self.effective(group.first).into())?;
            if clears {
                group.status.write(platform, u64::MAX)?;
            }
        }
        Ok(())
    }
}

pub(crate) fn find_handler(machine: &Machine<'_>, scope: Node, event: u8) -> Option<Handler> {
    [(b'L', Trigger::Level), (b'E', Trigger::Edge)]
        .into_iter()
        .find_map(|(prefix, trigger)| {
            let method = machine.child(scope, Segment::numbered(prefix, event))?;
            Some(Handler { method, trigger })
        })
}

pub(crate) fn handle(
    machine: &mut Machine<'_>,
    host: &mut dyn Host,
    method: Node,
    arguments: &[Object<'_>],
) -> Result<()> {
    let task = machine.spawn(method, arguments)?;
    machine.complete(host, task).map(drop).or(Ok(()))
}
