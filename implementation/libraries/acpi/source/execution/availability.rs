// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The availability of address spaces: where each is served, and which code hears of it.

use crate::bytecode::operation::Signature;
use crate::foundation::address::AddressSpace;
use crate::foundation::error::Result;
use crate::foundation::name::Segment;
use crate::machine::host::Host;
use crate::machine::memory::{CELL_SIZE, Link, Memory, index};
use crate::machine::namespace::Node;
use crate::machine::state::Machine;
use crate::machine::task::Task;
use crate::machine::value::{Activity, Block, Slot, Value};

const SCOPE: u32 = 0;
const CURSOR: u32 = 1;
const SPACE: u32 = 2;
const AVAILABILITY: u32 = 3;
const AUDIENCE: u32 = 4;
const ANSWER: u32 = 5;

const MOVE: u8 = 0;
const VISIT: u8 = 1;

const EVERYONE: Value = Value::Integer { value: 0 };
pub(super) const NEWCOMERS: Value = Value::Integer { value: 1 };

const FEWEST_CONNECTIONS: usize = 4;

const REGION_AVAILABILITY: Segment = Segment::literal(*b"_REG");
const BUS_NUMBER: Segment = Segment::literal(*b"_BBN");

#[derive(Default)]
struct Regions {
    known: Option<Slot>,
    new: Option<Slot>,
}

impl Memory<'_> {
    fn connection(&mut self, position: usize) -> Option<(AddressSpace, Slot)> {
        let mut effort = 1;
        let connection = match self.element(self.connections, position)? {
            Value::Connection { space, scope } => {
                let scope = self.validate(Node::from_bits(scope), &mut effort);
                scope.ok().map(|scope| (space.into(), scope))
            }
            _ => None,
        };
        self.charge(effort);
        connection
    }

    pub(crate) fn connect(&mut self, space: AddressSpace, scope: Slot) -> Result<()> {
        let mut vacancy = None;
        for position in 0..self.count(self.connections) {
            match self.connection(position) {
                Some(connection) if connection == (space, scope) => return Ok(()),
                None => vacancy = vacancy.or(Some(position)),
                _ => {}
            }
        }
        let connection = Value::Connection {
            space: space.into(),
            scope: self.node(scope).to_bits(),
        };
        let position = vacancy.map_or_else(|| self.extend_connections(), Ok)?;
        self.set_element(self.connections, position, connection)
    }

    fn extend_connections(&mut self) -> Result<usize> {
        let count = self.count(self.connections);
        let extended = self.allocate_values(count.saturating_mul(2).max(FEWEST_CONNECTIONS))?;
        self.copy(
            Self::start(self.connections),
            Self::start(extended),
            count.saturating_mul(CELL_SIZE),
        );
        self.connections = extended;
        Ok(count)
    }

    fn disconnect(&mut self, space: AddressSpace, scope: Slot) {
        for position in 0..self.count(self.connections) {
            if self.connection(position) == Some((space, scope)) {
                self.set_element(self.connections, position, Value::Uninitialized)
                    .unwrap_or_default();
            }
        }
    }

    fn encloses(&mut self, scope: Slot, slot: Slot) -> bool {
        let mut current = slot;
        while current != scope && current != Slot::NONE {
            self.charge(1);
            current = self.neighbor(current, Link::Parent);
        }
        current == scope
    }

    fn regions(&mut self, scope: Slot, space: AddressSpace, audience: Value) -> Regions {
        let mut regions = Regions::default();
        let mut child = self.neighbor(scope, Link::FirstChild);
        while let Some(slot) = child.present() {
            self.charge(1);
            if let Value::Region { block } = self.object(slot)
                && self.region(block).space == space
                && !self.is_unaware(slot)
            {
                let is_new = self.is_addressed(self.origin(slot), audience);
                let regions = if is_new {
                    &mut regions.new
                } else {
                    &mut regions.known
                };
                regions.get_or_insert(slot);
            }
            child = self.neighbor(slot, Link::NextSibling);
        }
        regions
    }

    fn is_addressed(&self, definition: Block, audience: Value) -> bool {
        match audience {
            Value::Definition { block } => definition == block,
            _ => audience == NEWCOMERS && self.is_newcomer(definition),
        }
    }

    fn is_concerned(&mut self, definition: Block, space: AddressSpace) -> bool {
        let mut node = self.definition_nodes(definition);
        while let Some(slot) = node.present() {
            self.charge(1);
            let is_concerned = match self.object(slot) {
                Value::Region { block } => self.region(block).space == space,
                _ => self.segment(slot) == REGION_AVAILABILITY,
            };
            if is_concerned {
                return true;
            }
            node = self.neighbor(slot, Link::Owned);
        }
        false
    }

    fn concerns(&mut self, space: AddressSpace, audience: Value) -> bool {
        let mut definition = self.definitions;
        while let Some(block) = definition.present() {
            self.charge(1);
            if self.is_addressed(block, audience) && self.is_concerned(block, space) {
                return true;
            }
            definition = self.following_definition(block);
        }
        false
    }

    fn is_always_available(&mut self, scope: Slot, space: AddressSpace) -> bool {
        match space {
            AddressSpace::SystemMemory | AddressSpace::SystemPort => true,
            AddressSpace::PeripheralConfiguration => self.search_child(scope, BUS_NUMBER).is_some(),
            _ => false,
        }
    }
}

impl Machine<'_> {
    pub fn connect(
        &mut self,
        host: &mut dyn Host,
        scope: Node,
        space: AddressSpace,
        is_available: bool,
    ) -> Result<()> {
        let task = self.spawn_connection(scope, space, is_available)?;
        self.complete(host, task).map(drop)
    }

    pub fn spawn_connection(
        &mut self,
        scope: Node,
        space: AddressSpace,
        is_available: bool,
    ) -> Result<Task> {
        let slot = self.memory.slot(scope)?;
        self.launch(|machine| {
            machine.begin_announcement((space, slot), is_available, EVERYONE)?;
            if is_available {
                return machine.memory.connect(space, slot);
            }
            machine.memory.disconnect(space, slot);
            Ok(())
        })
    }

    pub(super) fn introduce_next(&mut self, cursor: u32, audience: Value) -> Result<bool> {
        self.truncate(cursor.wrapping_add(1));
        self.ensure_capacity_after(cursor.wrapping_add(1))?;
        let position = self.position_operand(cursor);
        if index(position) >= self.memory.count(self.memory.connections) {
            return Ok(false);
        }
        let next = Value::Position {
            position: position.wrapping_add(1),
        };
        self.set_operand(cursor, next);
        if let Some((space, scope)) = self.memory.connection(index(position))
            && self.memory.concerns(space, audience)
        {
            self.begin_announcement((space, scope), true, audience)?;
        }
        Ok(true)
    }

    pub(super) fn introduce_region(&mut self, handler: Slot, space: AddressSpace) -> Result<()> {
        self.begin_announcement((space, handler), true, EVERYONE)?;
        self.record.stage = VISIT;
        Ok(())
    }

    fn begin_announcement(
        &mut self,
        (space, scope): (AddressSpace, Slot),
        is_available: bool,
        audience: Value,
    ) -> Result<()> {
        self.begin(
            Activity::Announcement,
            Signature::default(),
            self.record.limit,
        )?;
        self.push(Value::Alias { slot: scope });
        self.push(Value::Alias { slot: scope });
        for value in [u64::from(u8::from(space)), is_available.into()] {
            self.push(Value::Integer { value });
        }
        self.push(audience);
        Ok(())
    }

    pub(crate) fn announce_next(&mut self) -> Result<()> {
        let (scope, cursor) = (self.slot_operand(SCOPE), self.slot_operand(CURSOR));
        if self.record.stage == VISIT {
            self.record.stage = MOVE;
            let arguments = [self.operand(SPACE), self.operand(AVAILABILITY)];
            return if self.is_listening(cursor)? {
                self.consult(cursor, &arguments)
            } else {
                Ok(())
            };
        }
        self.truncate(ANSWER);
        let mut effort = 0;
        let next = self.memory.following(scope, cursor, true, &mut effort);
        self.memory.charge(effort);
        if next == Slot::NONE {
            return self.finish(Value::Uninitialized);
        }
        self.set_operand(CURSOR, Value::Alias { slot: next });
        self.record.stage = VISIT;
        Ok(())
    }

    fn is_listening(&mut self, handler: Slot) -> Result<bool> {
        let [space, ..] = self.integer(SPACE)?.to_le_bytes();
        let space = AddressSpace::from(space);
        let scope = self.memory.neighbor(handler, Link::Parent);
        if self.memory.segment(handler) != REGION_AVAILABILITY
            || self.memory.is_unaware(handler)
            || self.memory.is_always_available(scope, space)
        {
            return Ok(false);
        }
        let is_direct = scope == self.slot_operand(SCOPE) && scope != Slot::ROOT;
        let audience = self.operand(AUDIENCE);
        let origin = self.memory.origin(handler);
        let Regions { known, new } = self.memory.regions(scope, space, audience);
        let was_told = audience != EVERYONE && !self.memory.is_addressed(origin, audience);
        Ok(if was_told {
            !is_direct && known.is_none() && new.is_some()
        } else {
            is_direct || known.or(new).is_some()
        })
    }

    pub(super) fn listener(&mut self, region: Slot, space: AddressSpace) -> Option<Slot> {
        if !self.memory.is_temporary(region) {
            return None;
        }
        let scope = self.memory.neighbor(region, Link::Parent);
        let handler = self.memory.search_child(scope, REGION_AVAILABILITY)?;
        let is_first = self.memory.regions(scope, space, EVERYONE).known == Some(region);
        (is_first && self.is_connected(space, scope)).then_some(handler)
    }

    fn is_connected(&mut self, space: AddressSpace, scope: Slot) -> bool {
        (0..self.memory.count(self.memory.connections)).any(|position| {
            let connection = self.memory.connection(position);
            connection.is_some_and(|(candidate, root)| {
                candidate == space && self.memory.encloses(root, scope)
            })
        })
    }

    pub(super) fn consult(&mut self, slot: Slot, arguments: &[Value]) -> Result<()> {
        let slot = self.memory.target(slot);
        if matches!(self.memory.object(slot), Value::Method { .. }) {
            self.call_with(slot, arguments.iter().copied())
        } else {
            self.deliver_node(slot)
        }
    }
}
