// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Objects as the host sees them: borrowed views of results, and arguments of methods.

use core::fmt::{self, Debug, Formatter};
use core::ptr;

use crate::bytecode::assembly::{Buffer, Term};
use crate::bytecode::field::enclose;
use crate::bytecode::operation::Argument;
use crate::bytecode::token::Token;
use crate::foundation::bits::enumeration;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::name::Path;
use crate::foundation::reader::Reader;
use crate::foundation::text::Text;
use crate::foundation::writer::Writer;
use crate::machine::definition::Definition;
use crate::machine::memory::{Memory, index};
use crate::machine::namespace::Node;
use crate::machine::shape::{Shape, open_package};
use crate::machine::state::Machine;
use crate::machine::value::{Block, Slot, Value};

const NESTING_LIMIT: usize = 16;
const DESCRIPTION_LIMIT: usize = 0xFFFF;

enumeration! {
    pub enum ObjectType: u8 {
        Uninitialized = 0,
        Integer = 1,
        String = 2,
        Buffer = 3,
        Package = 4,
        FieldUnit = 5,
        Device = 6,
        Event = 7,
        Method = 8,
        Mutex = 9,
        OperationRegion = 10,
        PowerResource = 11,
        Processor = 12,
        ThermalZone = 13,
        BufferField = 14,
        DefinitionHandle = 15,
        Debug = 16,
    }
}

impl ObjectType {
    pub(crate) const fn of(value: Value) -> Self {
        match value {
            Value::Integer { .. } => Self::Integer,
            Value::String { .. } => Self::String,
            Value::Buffer { .. } => Self::Buffer,
            Value::Package { .. } => Self::Package,
            Value::FieldUnit { .. } => Self::FieldUnit,
            Value::Device => Self::Device,
            Value::Event { .. } => Self::Event,
            Value::Method { .. } | Value::InterfaceQuery => Self::Method,
            Value::Mutex { .. } => Self::Mutex,
            Value::Region { .. } => Self::OperationRegion,
            Value::PowerResource { .. } => Self::PowerResource,
            Value::Processor { .. } => Self::Processor,
            Value::ThermalZone => Self::ThermalZone,
            Value::BufferField { .. } | Value::ByteReference { .. } => Self::BufferField,
            Value::Definition { .. } => Self::DefinitionHandle,
            Value::Debug => Self::Debug,
            _ => Self::Uninitialized,
        }
    }

    pub(crate) const fn description(self) -> &'static str {
        match self {
            Self::Package => "[Package]",
            Self::Device => "[Device]",
            Self::Event => "[Event]",
            Self::Method => "[Control Method]",
            Self::Mutex => "[Mutex]",
            Self::OperationRegion => "[Operation Region]",
            Self::PowerResource => "[Power Resource]",
            Self::Processor => "[Processor]",
            Self::ThermalZone => "[Thermal Zone]",
            Self::Debug => "[Debug Object]",
            _ => "[Uninitialized Object]",
        }
    }
}

#[derive(Clone, Copy, Default)]
pub enum Object<'data> {
    #[default]
    Uninitialized,
    Integer(u64),
    String(Text<'data>),
    Buffer(&'data [u8]),
    Package(Package<'data>),
    Node(Node),
    Definition(Definition),
    Reference(Reference<'data>),
}

impl<'data> Object<'data> {
    const fn mismatch(&self) -> Error {
        match self {
            Self::Uninitialized => Error::UninitializedValue,
            _ => Error::UnexpectedType,
        }
    }

    pub fn read<Value: Shape<'data>>(self) -> Result<Value> {
        Value::from_object(self)
    }

    pub const fn integer(&self) -> Result<u64> {
        if let Self::Integer(value) = self {
            Ok(*value)
        } else {
            Err(self.mismatch())
        }
    }

    pub const fn text(&self) -> Result<Text<'data>> {
        if let Self::String(text) = self {
            Ok(*text)
        } else {
            Err(self.mismatch())
        }
    }

    pub const fn buffer(&self) -> Result<&'data [u8]> {
        if let Self::Buffer(bytes) = self {
            Ok(bytes)
        } else {
            Err(self.mismatch())
        }
    }

    pub const fn package(&self) -> Result<Package<'data>> {
        if let Self::Package(package) = self {
            Ok(*package)
        } else {
            Err(self.mismatch())
        }
    }

    pub const fn node(&self) -> Result<Node> {
        if let Self::Node(node) = self {
            Ok(*node)
        } else {
            Err(self.mismatch())
        }
    }

    fn assemble_nested(
        &self,
        place: Argument,
        depth: usize,
        budget: &mut usize,
        writer: &mut Writer<'_>,
    ) -> Result<()> {
        *budget = budget.checked_sub(1).ok_or(Error::ValueOutOfRange)?;
        match self {
            Self::Integer(value) => value.assemble(place, writer),
            Self::String(text) => Token::String(*text).assemble(place, writer),
            Self::Buffer(bytes) => Buffer(bytes).assemble(place, writer),
            Self::Package(package) if matches!(place, Argument::Term | Argument::Elements) => {
                let depth = depth.checked_sub(1).ok_or(Error::ValueOutOfRange)?;
                let start = open_package(package.length(), writer)?;
                for element in package.iter() {
                    element.assemble_nested(Argument::Elements, depth, budget, writer)?;
                }
                enclose(start, writer)
            }
            Self::Package(_) => Err(Error::InvalidInstruction),
            _ => Err(self.mismatch()),
        }
    }

    fn equals(&self, other: &Object<'_>, depth: usize, budget: &mut usize) -> bool {
        *budget = budget.saturating_sub(1);
        match (self, other) {
            (Self::Uninitialized, Object::Uninitialized) => true,
            (Self::Integer(value), Object::Integer(other)) => value == other,
            (Self::String(text), Object::String(other)) => text == other,
            (Self::Buffer(bytes), Object::Buffer(other)) => bytes == other,
            (Self::Node(node), Object::Node(other)) => node == other,
            (Self::Definition(definition), Object::Definition(other)) => definition == other,
            (Self::Package(package), Object::Package(other)) => {
                package.is(other) || package.equals(other, depth, budget)
            }
            (Self::Reference(reference), Object::Reference(other)) => {
                let (target, other_target) = (reference.target(), other.target());
                let is_deeper = depth != 0 && *budget != 0;
                let depth = depth.saturating_sub(1);
                reference.is(other) || is_deeper && target.equals(&other_target, depth, budget)
            }
            _ => false,
        }
    }

    fn describe(
        &self,
        formatter: &mut Formatter<'_>,
        depth: usize,
        budget: &mut usize,
    ) -> fmt::Result {
        *budget = budget.saturating_sub(1);
        match self {
            Self::Uninitialized => formatter.write_str("Uninitialized"),
            Self::Integer(value) => write!(formatter, "{value:#X}"),
            Self::String(text) => {
                let (visible, ending) = shorten(text.bytes(), budget);
                write!(formatter, "{:?}{ending}", Text::new(visible))
            }
            Self::Buffer(bytes) => {
                let (visible, ending) = shorten(bytes, budget);
                write!(formatter, "Buffer({visible:02X?}{ending})")
            }
            Self::Node(node) => Debug::fmt(node, formatter),
            Self::Definition(definition) => Debug::fmt(definition, formatter),
            Self::Package(_) | Self::Reference(_) if depth == 0 => formatter.write_str("..."),
            Self::Package(package) => {
                formatter.write_str("Package[")?;
                for (position, object) in package.iter().enumerate() {
                    if position != 0 {
                        formatter.write_str(", ")?;
                    }
                    if *budget == 0 {
                        formatter.write_str("...")?;
                        break;
                    }
                    object.describe(formatter, depth.saturating_sub(1), budget)?;
                }
                formatter.write_str("]")
            }
            Self::Reference(reference) => {
                formatter.write_str("Reference(")?;
                let target = reference.target();
                target.describe(formatter, depth.saturating_sub(1), budget)?;
                formatter.write_str(")")
            }
        }
    }
}

impl PartialEq for Object<'_> {
    fn eq(&self, other: &Self) -> bool {
        let mut budget = DESCRIPTION_LIMIT;
        self.equals(other, NESTING_LIMIT, &mut budget)
    }
}

impl Eq for Object<'_> {}

impl Debug for Object<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let mut budget = DESCRIPTION_LIMIT;
        self.describe(formatter, NESTING_LIMIT, &mut budget)
    }
}

impl Term for Object<'_> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        let mut budget = DESCRIPTION_LIMIT;
        self.assemble_nested(place, NESTING_LIMIT, &mut budget, writer)
    }
}

fn shorten<'data>(bytes: &'data [u8], budget: &mut usize) -> (&'data [u8], &'static str) {
    let length = bytes.len().min(*budget);
    *budget = budget.saturating_sub(length);
    let visible = bytes.get(..length).unwrap_or(bytes);
    (visible, if length < bytes.len() { "..." } else { "" })
}

impl From<u64> for Object<'_> {
    fn from(value: u64) -> Self {
        Self::Integer(value)
    }
}

impl<'data> From<&'data str> for Object<'data> {
    fn from(text: &'data str) -> Self {
        Self::String(text.into())
    }
}

impl<'data> From<&'data [u8]> for Object<'data> {
    fn from(bytes: &'data [u8]) -> Self {
        Self::Buffer(bytes)
    }
}

impl<'data> From<&'data [Self]> for Object<'data> {
    fn from(objects: &'data [Self]) -> Self {
        Self::Package(Package::new(objects))
    }
}

impl From<Node> for Object<'_> {
    fn from(node: Node) -> Self {
        Self::Node(node)
    }
}

#[derive(Clone, Copy)]
pub struct Package<'data> {
    source: Source<'data>,
}

#[derive(Clone, Copy)]
enum Source<'data> {
    Supplied(&'data [Object<'data>]),
    Resident {
        memory: &'data Memory<'data>,
        block: Block,
    },
}

impl<'data> Package<'data> {
    #[must_use]
    pub const fn new(objects: &'data [Object<'data>]) -> Self {
        Self {
            source: Source::Supplied(objects),
        }
    }

    #[must_use]
    pub fn length(&self) -> usize {
        match self.source {
            Source::Supplied(objects) => objects.len(),
            Source::Resident { memory, block } => memory.count(block),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.length() == 0
    }

    #[must_use]
    pub fn get(&self, position: usize) -> Option<Object<'data>> {
        match self.source {
            Source::Supplied(objects) => objects.get(position).copied(),
            Source::Resident { memory, block } => memory
                .element(block, position)
                .map(|element| memory.view(element)),
        }
    }

    pub fn element(&self, position: usize) -> Result<Object<'data>> {
        self.get(position).ok_or(Error::IndexOutOfBounds)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = Object<'data>> + use<'data> {
        let package = *self;
        (0..self.length()).map(move |position| package.get(position).unwrap_or_default())
    }

    fn is(&self, other: &Package<'_>) -> bool {
        match (self.source, other.source) {
            (Source::Supplied(objects), Source::Supplied(other)) => ptr::eq(objects, other),
            (
                Source::Resident { memory, block },
                Source::Resident {
                    memory: other_memory,
                    block: other_block,
                },
            ) => ptr::eq(memory, other_memory) && block == other_block,
            _ => false,
        }
    }

    fn equals(&self, other: &Package<'_>, depth: usize, budget: &mut usize) -> bool {
        let Some(depth) = depth.checked_sub(1) else {
            return false;
        };
        self.length() == other.length()
            && self
                .iter()
                .zip(other.iter())
                .all(|(left, right)| *budget != 0 && left.equals(&right, depth, budget))
    }
}

impl PartialEq for Package<'_> {
    fn eq(&self, other: &Self) -> bool {
        Object::Package(*self) == Object::Package(*other)
    }
}

impl Eq for Package<'_> {}

impl Debug for Package<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Debug::fmt(&Object::Package(*self), formatter)
    }
}

#[derive(Clone, Copy)]
pub struct Reference<'data> {
    memory: &'data Memory<'data>,
    value: Value,
}

impl<'data> Reference<'data> {
    fn is(&self, other: &Reference<'_>) -> bool {
        ptr::eq(self.memory, other.memory) && self.value == other.value
    }

    #[must_use]
    pub fn target(&self) -> Object<'data> {
        let (block, position) = match self.value {
            Value::ByteReference {
                block,
                index: position,
            } => {
                let byte = self
                    .memory
                    .bytes(block)
                    .get(index(position))
                    .copied()
                    .unwrap_or_default();
                return Object::Integer(byte.into());
            }
            Value::ElementReference { block, index } => (block, index),
            Value::LocalReference { block } => (block, 0),
            _ => return Object::Uninitialized,
        };
        let element = self.memory.element(block, index(position));
        self.memory.view(element.unwrap_or(Value::Uninitialized))
    }
}

impl PartialEq for Reference<'_> {
    fn eq(&self, other: &Self) -> bool {
        Object::Reference(*self) == Object::Reference(*other)
    }
}

impl Eq for Reference<'_> {}

impl Debug for Reference<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Debug::fmt(&Object::Reference(*self), formatter)
    }
}

impl Memory<'_> {
    pub(crate) fn view(&self, value: Value) -> Object<'_> {
        match value {
            Value::Integer { value } => Object::Integer(value),
            Value::String { block } => Object::String(Text::new(self.bytes(block))),
            Value::Buffer { block } => Object::Buffer(self.bytes(block)),
            Value::Package { block } => Object::Package(Package {
                source: Source::Resident {
                    memory: self,
                    block,
                },
            }),
            Value::Definition { block } => Object::Definition(self.definition(block)),
            Value::NodeReference { slot } => Object::Node(self.node(slot)),
            Value::Alias { slot } => self.view_named(slot),
            Value::UnresolvedName { slot, position } => self
                .resolve_at(slot, position, &mut 0)
                .map_or(Object::Uninitialized, |slot| self.view_named(slot)),
            Value::ElementReference { .. }
            | Value::ByteReference { .. }
            | Value::LocalReference { .. } => Object::Reference(Reference {
                memory: self,
                value,
            }),
            _ => Object::Uninitialized,
        }
    }

    fn view_named(&self, slot: Slot) -> Object<'_> {
        match self.object(slot) {
            object @ (Value::Integer { .. }
            | Value::String { .. }
            | Value::Buffer { .. }
            | Value::Package { .. }
            | Value::Definition { .. }) => self.view(object),
            _ => Object::Node(self.node(slot)),
        }
    }

    pub(crate) fn resolve_at(
        &self,
        scope: Slot,
        position: u32,
        effort: &mut usize,
    ) -> Option<Slot> {
        let start = index(position);
        let mut reader = Reader::at(self.code().get(start..)?, start);
        self.resolve(scope, &Path::decode(&mut reader).ok()?, effort)
    }

    pub(crate) fn import(&mut self, object: &Object<'_>, depth: usize) -> Result<Value> {
        Ok(match object {
            Object::Uninitialized => Value::Uninitialized,
            Object::Integer(value) => Value::Integer { value: *value },
            Object::String(text) => Value::String {
                block: self.allocate_from(text.bytes())?,
            },
            Object::Buffer(bytes) => Value::Buffer {
                block: self.allocate_from(bytes)?,
            },
            Object::Node(node) => Value::NodeReference {
                slot: self.target(self.slot(*node)?),
            },
            Object::Definition(definition) => Value::Definition {
                block: self.definition_block(*definition)?,
            },
            Object::Reference(_) => return Err(Error::UnexpectedType),
            Object::Package(package) => {
                let depth = depth.checked_sub(1).ok_or(Error::ValueOutOfRange)?;
                let block = self.allocate_values(package.length())?;
                for (position, element) in package.iter().enumerate() {
                    let element = self.import(&element, depth)?;
                    let element = self.own(element)?;
                    self.set_element(block, position, element)?;
                }
                Value::Package { block }
            }
        })
    }
}

impl Machine<'_> {
    pub fn object(&self, node: Node) -> Result<Object<'_>> {
        self.memory
            .slot(node)
            .map(|slot| self.memory.view_named(slot))
    }

    pub fn define(&mut self, scope: Node, name: &str, object: &Object<'_>) -> Result<Node> {
        let scope = self.memory.slot(scope)?;
        self.with_collection(|machine| {
            let path = Path::parse(name)?;
            let (parent, segment) = machine.memory.resolve_parent(scope, &path, &mut 0)?;
            if machine.memory.child(parent, segment, &mut 0).is_some() {
                return Err(Error::DuplicateName);
            }
            let value = machine.import(object)?;
            let slot = machine.memory.create(parent, segment, value)?;
            Ok(machine.memory.node(slot))
        })
    }

    pub fn remove(&mut self, node: Node) -> Result<()> {
        let slot = self.memory.slot(node)?;
        if slot == Slot::ROOT {
            return Err(Error::UnexpectedType);
        }
        self.memory.remove(slot);
        Ok(())
    }

    pub(crate) fn import(&mut self, object: &Object<'_>) -> Result<Value> {
        let value = self.memory.import(object, NESTING_LIMIT)?;
        self.memory.own(value)
    }
}
