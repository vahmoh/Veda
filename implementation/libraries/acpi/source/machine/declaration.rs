// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// What the firmware declared about a node, without evaluating anything.

use crate::bytecode::attribute::{AccessAttribute, AccessType, MethodFlags, UpdateRule};
use crate::bytecode::decoder::Resolver;
use crate::foundation::address::AddressSpace;
use crate::foundation::error::Result;
use crate::foundation::name::{Path, Segment};
use crate::machine::namespace::Node;
use crate::machine::object::ObjectType;
use crate::machine::state::Machine;
use crate::machine::value::{Block, Slot, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Declaration<'machine> {
    Alias(Node),
    Data(ObjectType),
    Device,
    Event,
    Field(Field<'machine>),
    BufferField {
        offset: u32,
        bits: u32,
        is_slice: bool,
    },
    Method(MethodFlags),
    Mutex {
        level: u8,
    },
    PowerResource {
        level: u8,
        order: u16,
    },
    Processor {
        identifier: u8,
        address: u32,
        length: u16,
    },
    Region {
        space: AddressSpace,
        address: u64,
        length: u64,
    },
    ThermalZone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field<'machine> {
    pub region: Option<Node>,
    pub offset: u32,
    pub bits: u32,
    pub access: AccessType,
    pub is_locked: bool,
    pub update: UpdateRule,
    pub attribute: AccessAttribute,
    pub access_length: u8,
    pub bank: Option<u64>,
    pub connection: Option<&'machine [u8]>,
}

impl Machine<'_> {
    pub fn declaration(&self, node: Node) -> Result<Declaration<'_>> {
        let slot = self.memory.slot(node)?;
        Ok(match self.memory.object(slot) {
            Value::Alias { slot } => Declaration::Alias(self.memory.node(slot)),
            Value::Device => Declaration::Device,
            Value::Event { .. } => Declaration::Event,
            Value::FieldUnit {
                group,
                offset,
                length,
            } => Declaration::Field(self.describe_field(group, offset, length)),
            Value::BufferField {
                is_slice,
                offset,
                length,
                ..
            } => Declaration::BufferField {
                offset,
                bits: length,
                is_slice,
            },
            Value::Method { flags, .. } => Declaration::Method(MethodFlags::from_bits(flags)),
            Value::InterfaceQuery => Declaration::Method(MethodFlags {
                arguments: 1,
                is_serialized: false,
                level: 0,
            }),
            Value::Mutex { block } => Declaration::Mutex {
                level: self.memory.lock(block).level,
            },
            Value::PowerResource { level, order } => Declaration::PowerResource { level, order },
            Value::Processor {
                identifier,
                length,
                address,
            } => Declaration::Processor {
                identifier,
                address,
                length,
            },
            Value::Region { block } => {
                let region = self.memory.region(block);
                Declaration::Region {
                    space: region.space,
                    address: region.address,
                    length: region.length,
                }
            }
            Value::ThermalZone => Declaration::ThermalZone,
            value => Declaration::Data(ObjectType::of(value)),
        })
    }

    fn describe_field(&self, group: Block, offset: u32, bits: u32) -> Field<'_> {
        let group = self.memory.group(group);
        let region = match group.target {
            Value::Region { block } => self.memory.region(block).node.present(),
            _ => None,
        };
        let is_banked = matches!(
            (group.target, group.register),
            (Value::Region { .. }, Value::FieldUnit { .. })
        );
        let connection = match group.connection {
            Value::Buffer { block } => Some(self.memory.bytes(block)),
            _ => None,
        };
        Field {
            region: region.map(|slot: Slot| self.memory.node(slot)),
            offset,
            bits,
            access: group.access.kind,
            is_locked: group.access.is_locked,
            update: group.access.update,
            attribute: group.access.attribute,
            access_length: group.access.length,
            bank: is_banked.then_some(group.bank),
            connection,
        }
    }
}

impl Resolver for Machine<'_> {
    fn parent(&self, object: u64) -> Option<u64> {
        self.parent(Node::from_bits(object)).map(Node::to_bits)
    }

    fn child(&self, object: u64, name: Segment) -> Option<u64> {
        self.child(Node::from_bits(object), name).map(Node::to_bits)
    }

    fn arguments(&self, object: u64) -> Option<u8> {
        match self.declaration(Node::from_bits(object)).ok()? {
            Declaration::Method(flags) => Some(flags.arguments),
            _ => None,
        }
    }

    fn locate(&self, scope: u64, path: &Path<'_>) -> Option<u64> {
        let found = self.locate(Node::from_bits(scope), path);
        found.ok().map(Node::to_bits)
    }
}
