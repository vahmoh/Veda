// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The namespace: constant time lookup, ordered children and handles that detect staleness.

use core::fmt::{self, Debug, Display, Formatter};
use core::mem::{replace, take};

use crate::foundation::error::{Error, Result};
use crate::foundation::name::{LONGEST_PATH, Origin, Path, Segment};
use crate::machine::memory::{CELL_SIZE, Header, Link, Memory, index, offset};
use crate::machine::object::ObjectType;
use crate::machine::state::Machine;
use crate::machine::value::{Block, Slot, Value};

const NODE_LENGTH: usize = 3_usize.saturating_mul(CELL_SIZE);
const INITIAL_BUCKETS: usize = 64;
const BUCKET_SIZE: usize = size_of::<u32>();
const BUCKETS_PER_CELL: u32 = 4;
const HASH_MULTIPLIER: u64 = 0x9E37_79B9_7F4A_7C15;

impl Memory<'_> {
    pub(crate) fn establish(&mut self) -> Result<()> {
        let name = Segment::literal(*b"\\___");
        let root = self.allocate_node((Slot::NONE, 0), name, Value::Device)?;
        self.buckets = self.allocate_bytes(INITIAL_BUCKETS.saturating_mul(BUCKET_SIZE))?;
        self.insert(root);
        Ok(())
    }

    fn allocate_node(
        &mut self,
        (parent, depth): (Slot, u32),
        segment: Segment,
        value: Value,
    ) -> Result<Slot> {
        let depth = depth.wrapping_shl(Header::DEPTH_SHIFT);
        let flags = Header::IS_NODE | Header::IS_LINKED | depth;
        let slot = Slot(self.allocate(NODE_LENGTH, flags)?.0);
        let identity = self.identify();
        self.set_link(slot, Link::Identity, identity);
        self.set_link(slot, Link::Segment, u32::from_le_bytes(segment.bytes()));
        self.set_link(slot, Link::Parent, parent.0);
        self.set_object(slot, value);
        Ok(slot)
    }

    fn depth(&self, slot: Slot) -> u32 {
        self.link(slot, Link::Flags)
            .wrapping_shr(Header::DEPTH_SHIFT)
    }

    fn is_linked(&self, slot: Slot) -> bool {
        self.link(slot, Link::Flags) & Header::IS_LINKED != 0
    }

    #[inline]
    fn bucket(&self, parent: Slot, segment: u32) -> (u32, usize) {
        let count = offset(self.length(self.buckets) / BUCKET_SIZE);
        let key = u64::from(parent.0).wrapping_shl(32) | u64::from(segment);
        let mixed = key.wrapping_mul(HASH_MULTIPLIER);
        let hash =
            u32::try_from(mixed.wrapping_shr(32)).unwrap_or_default() & count.wrapping_sub(1);
        let cell = self
            .buckets
            .0
            .wrapping_add(1)
            .wrapping_add(hash / BUCKETS_PER_CELL);
        (cell, index(hash % BUCKETS_PER_CELL))
    }

    #[inline]
    pub(crate) fn child(&self, parent: Slot, segment: Segment, effort: &mut usize) -> Option<Slot> {
        let segment = u32::from_le_bytes(segment.bytes());
        let (cell, position) = self.bucket(parent, segment);
        let mut candidate = Slot(self.word(cell, position));
        *effort = effort.saturating_add(1);
        while let Some(slot) = candidate.present() {
            *effort = effort.saturating_add(1);
            if self.link(slot, Link::Segment) == segment
                && self.link(slot, Link::Parent) == parent.0
            {
                return Some(slot);
            }
            candidate = self.neighbor(slot, Link::Collision);
        }
        None
    }

    pub(crate) fn search_child(&mut self, parent: Slot, segment: Segment) -> Option<Slot> {
        let mut effort = 0;
        let child = self.child(parent, segment, &mut effort);
        self.charge(effort);
        child
    }

    #[inline]
    pub(crate) fn target(&self, slot: Slot) -> Slot {
        if let Value::Alias { slot } = self.object(slot) {
            slot
        } else {
            slot
        }
    }

    fn ascend(&self, scope: Slot, origin: Origin, effort: &mut usize) -> Option<Slot> {
        match origin {
            Origin::Root => Some(Slot::ROOT),
            Origin::Scope { ascent } => {
                *effort = effort.saturating_add(ascent / CELL_SIZE);
                (0..ascent).try_fold(scope, |slot, _| self.neighbor(slot, Link::Parent).present())
            }
        }
    }

    pub(crate) fn resolve(&self, scope: Slot, path: &Path<'_>, effort: &mut usize) -> Option<Slot> {
        if let Some(name) = path.lone_segment() {
            return self.search(scope, name, effort);
        }
        let origin = self.ascend(scope, path.origin(), effort)?;
        path.segments().try_fold(origin, |scope, name| {
            self.child(scope, name, effort)
                .map(|slot| self.target(slot))
        })
    }

    fn search(&self, scope: Slot, name: Segment, effort: &mut usize) -> Option<Slot> {
        let mut scope = scope;
        loop {
            if let Some(slot) = self.child(scope, name, effort) {
                return Some(self.target(slot));
            }
            scope = self.neighbor(scope, Link::Parent).present()?;
        }
    }

    pub(crate) fn resolve_parent(
        &self,
        scope: Slot,
        path: &Path<'_>,
        effort: &mut usize,
    ) -> Result<(Slot, Segment)> {
        let mut parent = self
            .ascend(scope, path.origin(), effort)
            .ok_or(Error::UndefinedName)?;
        let mut segments = path.segments();
        let mut last = segments.next().ok_or(Error::DuplicateName)?;
        for segment in segments {
            parent = self.target(
                self.child(parent, last, effort)
                    .ok_or(Error::UndefinedName)?,
            );
            last = segment;
        }
        Ok((parent, last))
    }

    pub(crate) fn create(&mut self, parent: Slot, segment: Segment, value: Value) -> Result<Slot> {
        if !self.is_linked(parent) {
            return Err(Error::StaleHandle);
        }
        let depth = self.depth(parent).saturating_add(1);
        if depth > LONGEST_PATH.into() {
            return Err(Error::ValueOutOfRange);
        }
        if index(self.population) >= self.length(self.buckets) / BUCKET_SIZE {
            self.expand();
        }
        let slot = self.allocate_node((parent, depth), segment, value)?;
        self.insert(slot);
        if let Some(first) = self.neighbor(parent, Link::FirstChild).present() {
            let last = self.neighbor(first, Link::PreviousSibling);
            self.set_link(last, Link::NextSibling, slot.0);
            self.set_link(slot, Link::PreviousSibling, last.0);
            self.set_link(first, Link::PreviousSibling, slot.0);
        } else {
            self.set_link(parent, Link::FirstChild, slot.0);
            self.set_link(slot, Link::PreviousSibling, slot.0);
        }
        Ok(slot)
    }

    fn insert(&mut self, slot: Slot) {
        self.population = self.population.saturating_add(1);
        let (cell, position) = self.bucket(
            self.neighbor(slot, Link::Parent),
            self.link(slot, Link::Segment),
        );
        let first = self.word(cell, position);
        self.set_link(slot, Link::Collision, first);
        self.set_word(cell, position, slot.0);
    }

    fn expand(&mut self) {
        let doubled = self.length(self.buckets).saturating_mul(2);
        if let Ok(buckets) = self.allocate_bytes(doubled) {
            self.buckets = buckets;
            let population = take(&mut self.population);
            self.charge(index(population));
            let mut next = Slot::ROOT;
            while let Some(slot) = next.present() {
                self.insert(slot);
                next = self.following(Slot::ROOT, slot, true, &mut 0);
            }
        }
    }

    pub(crate) fn remove(&mut self, slot: Slot) {
        let mut current = slot;
        loop {
            if let Some(child) = self.neighbor(current, Link::FirstChild).present() {
                current = child;
                continue;
            }
            self.unlink(current);
            if current == slot {
                break;
            }
            current = self.neighbor(current, Link::Parent);
        }
    }

    fn unlink(&mut self, slot: Slot) {
        let flags = self.link(slot, Link::Flags);
        if flags & Header::IS_LINKED == 0 {
            return;
        }
        self.charge(1);
        let parent = self.neighbor(slot, Link::Parent);
        let first = self.neighbor(parent, Link::FirstChild);
        let next = self.neighbor(slot, Link::NextSibling);
        let previous = self.neighbor(slot, Link::PreviousSibling);
        if first == slot {
            self.set_link(parent, Link::FirstChild, next.0);
        } else {
            self.set_link(previous, Link::NextSibling, next.0);
        }
        let successor = next.present().unwrap_or(first);
        self.set_link(successor, Link::PreviousSibling, previous.0);
        self.unchain(slot, parent);
        self.population = self.population.saturating_sub(1);
        self.set_link(slot, Link::NextSibling, 0);
        self.set_link(slot, Link::Flags, flags & !Header::IS_LINKED);
    }

    fn unchain(&mut self, slot: Slot, parent: Slot) {
        let following = self.link(slot, Link::Collision);
        let (cell, position) = self.bucket(parent, self.link(slot, Link::Segment));
        let mut current = Slot(self.word(cell, position));
        if current == slot {
            self.set_word(cell, position, following);
            return;
        }
        while let Some(preceding) = current.present() {
            self.charge(1);
            current = self.neighbor(preceding, Link::Collision);
            if current == slot {
                self.set_link(preceding, Link::Collision, following);
                return;
            }
        }
    }

    pub(crate) fn assign_to_definition(&mut self, slot: Slot, definition: Block) {
        let first = self.definition_nodes(definition);
        self.set_link(slot, Link::Owned, first.0);
        self.set_link(slot, Link::Owner, definition.0);
        self.set_definition_nodes(definition, slot);
    }

    pub(crate) fn assign_to_task(&mut self, slot: Slot, first: Slot, task: u32) {
        let flags = self.link(slot, Link::Flags);
        self.set_link(slot, Link::Flags, flags | Header::IS_TEMPORARY);
        self.set_link(slot, Link::Owned, first.0);
        self.set_link(slot, Link::Owner, task);
    }

    pub(crate) fn is_temporary(&self, slot: Slot) -> bool {
        self.link(slot, Link::Flags) & Header::IS_TEMPORARY != 0
    }

    pub(crate) fn origin(&self, slot: Slot) -> Block {
        if self.is_temporary(slot) {
            Block::NONE
        } else {
            Block(self.link(slot, Link::Owner))
        }
    }

    pub(crate) fn remove_owned(&mut self, first: Slot) {
        let mut current = first;
        while let Some(slot) = current.present() {
            current = self.neighbor(slot, Link::Owned);
            self.set_link(slot, Link::Owned, 0);
            self.remove(slot);
        }
    }

    pub(crate) fn segment(&self, slot: Slot) -> Segment {
        Segment::literal(self.link(slot, Link::Segment).to_le_bytes())
    }

    pub(crate) fn node(&self, slot: Slot) -> Node {
        Node {
            slot: slot.0,
            identity: self.link(slot, Link::Identity),
        }
    }

    pub(crate) fn slot(&self, node: Node) -> Result<Slot> {
        self.validate(node, &mut 0)
    }

    pub(crate) fn validate(&self, node: Node, effort: &mut usize) -> Result<Slot> {
        let slot = Slot(node.slot);
        let parent = self.neighbor(slot, Link::Parent);
        let (cell, position) = self.bucket(parent, self.link(slot, Link::Segment));
        let mut candidate = Slot(self.word(cell, position));
        while candidate != slot {
            *effort = effort.saturating_add(1);
            candidate.present().ok_or(Error::StaleHandle)?;
            candidate = self.neighbor(candidate, Link::Collision);
        }
        let is_current = self.link(slot, Link::Identity) == node.identity;
        is_current.then_some(slot).ok_or(Error::StaleHandle)
    }

    fn successor(&self, slot: Slot, effort: &mut usize) -> Slot {
        if self.is_linked(slot) {
            return self.neighbor(slot, Link::NextSibling);
        }
        let identity = self.link(slot, Link::Identity);
        let mut sibling = self.neighbor(self.neighbor(slot, Link::Parent), Link::FirstChild);
        while let Some(candidate) = sibling.present()
            && self.link(candidate, Link::Identity) < identity
        {
            *effort = effort.saturating_add(1);
            sibling = self.neighbor(candidate, Link::NextSibling);
        }
        sibling
    }

    pub(crate) fn following(
        &self,
        root: Slot,
        last: Slot,
        is_descending: bool,
        effort: &mut usize,
    ) -> Slot {
        let child = self.neighbor(last, Link::FirstChild);
        if is_descending && child != Slot::NONE {
            return child;
        }
        let mut current = last;
        while current != root && current != Slot::NONE {
            let next = self.successor(current, effort);
            if next != Slot::NONE {
                return next;
            }
            current = self.neighbor(current, Link::Parent);
        }
        Slot::NONE
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Node {
    slot: u32,
    identity: u32,
}

impl Node {
    pub const ROOT: Self = Self {
        slot: Slot::ROOT.0,
        identity: 1,
    };

    pub(crate) fn to_bits(self) -> u64 {
        u64::from(self.identity).wrapping_shl(32) | u64::from(self.slot)
    }

    pub(crate) fn from_bits(bits: u64) -> Self {
        if bits == 0 {
            return Self::ROOT;
        }
        Self {
            slot: u32::try_from(bits & u64::from(u32::MAX)).unwrap_or_default(),
            identity: u32::try_from(bits.wrapping_shr(32)).unwrap_or_default(),
        }
    }
}

impl Machine<'_> {
    pub fn find(&self, scope: Node, path: &str) -> Result<Node> {
        self.locate(scope, &Path::parse(path)?)
    }

    pub fn locate(&self, scope: Node, path: &Path<'_>) -> Result<Node> {
        let scope = self.memory.slot(scope)?;
        let found = self
            .memory
            .resolve(scope, path, &mut 0)
            .ok_or(Error::UndefinedName)?;
        Ok(self.memory.node(found))
    }

    #[must_use]
    pub fn child(&self, node: Node, name: Segment) -> Option<Node> {
        let parent = self.memory.slot(node).ok()?;
        let child = self.memory.child(parent, name, &mut 0)?;
        Some(self.memory.node(self.memory.target(child)))
    }

    #[must_use]
    pub fn parent(&self, node: Node) -> Option<Node> {
        let slot = self.memory.slot(node).ok()?;
        self.memory
            .neighbor(slot, Link::Parent)
            .present()
            .map(|parent| self.memory.node(parent))
    }

    #[must_use]
    pub fn name(&self, node: Node) -> Option<Segment> {
        let slot = self.memory.slot(node).ok()?;
        (slot != Slot::ROOT).then(|| self.memory.segment(slot))
    }

    pub fn kind(&self, node: Node) -> Result<ObjectType> {
        self.memory
            .slot(node)
            .map(|slot| ObjectType::of(self.memory.object(slot)))
    }

    #[must_use]
    pub const fn path(&self, node: Node) -> NodePath<'_> {
        NodePath {
            machine: self,
            node,
        }
    }

    #[must_use]
    pub fn children(&self, node: Node) -> Children<'_> {
        let first = self.memory.slot(node).map_or(Slot::NONE, |slot| {
            self.memory.neighbor(slot, Link::FirstChild)
        });
        Children {
            machine: self,
            next: first,
        }
    }

    #[must_use]
    pub fn descendants(&self, node: Node) -> Descendants<'_> {
        let root = self.memory.slot(node).unwrap_or(Slot::NONE);
        Descendants {
            machine: self,
            root,
            last: root,
            is_descending: true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Walk {
    root: Node,
    last: Node,
    is_descending: bool,
}

impl Walk {
    #[must_use]
    pub const fn new(root: Node) -> Self {
        Self {
            root,
            last: root,
            is_descending: true,
        }
    }

    pub fn next(&mut self, machine: &Machine<'_>) -> Option<Node> {
        let memory = &machine.memory;
        let last = memory.slot(self.last).ok()?;
        let is_descending = replace(&mut self.is_descending, true);
        let next = memory.following(Slot(self.root.slot), last, is_descending, &mut 0);
        self.last = memory.node(next.present()?);
        Some(self.last)
    }

    pub const fn skip_children(&mut self) {
        self.is_descending = false;
    }
}

#[derive(Clone, Copy)]
pub struct NodePath<'machine> {
    machine: &'machine Machine<'machine>,
    node: Node,
}

impl Display for NodePath<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let memory = &self.machine.memory;
        let parent = |slot: &Slot| memory.neighbor(*slot, Link::Parent).present();
        let Ok(slot) = memory.slot(self.node) else {
            return formatter.write_str("?");
        };
        let ancestors = core::iter::successors(Some(slot), parent);
        let depth = ancestors.clone().count().saturating_sub(1);
        formatter.write_str("\\")?;
        for position in (0..depth).rev() {
            let ancestor = ancestors.clone().nth(position).unwrap_or(slot);
            let separator = if position == 0 { "" } else { "." };
            write!(formatter, "{}{separator}", memory.segment(ancestor))?;
        }
        Ok(())
    }
}

impl Debug for NodePath<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(self, formatter)
    }
}

#[derive(Clone, Debug)]
pub struct Children<'machine> {
    machine: &'machine Machine<'machine>,
    next: Slot,
}

impl Iterator for Children<'_> {
    type Item = Node;

    fn next(&mut self) -> Option<Node> {
        let slot = self.next.present()?;
        self.next = self.machine.memory.neighbor(slot, Link::NextSibling);
        Some(self.machine.memory.node(slot))
    }
}

#[derive(Clone, Debug)]
pub struct Descendants<'machine> {
    machine: &'machine Machine<'machine>,
    root: Slot,
    last: Slot,
    is_descending: bool,
}

impl Descendants<'_> {
    pub const fn skip_children(&mut self) {
        self.is_descending = false;
    }
}

impl Iterator for Descendants<'_> {
    type Item = Node;

    fn next(&mut self) -> Option<Node> {
        let memory = &self.machine.memory;
        let is_descending = replace(&mut self.is_descending, true);
        let next = memory.following(self.root, self.last, is_descending, &mut 0);
        self.last = next.present()?;
        Some(memory.node(next))
    }
}
