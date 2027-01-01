// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Syntax trees become machine code: one pass measures every term, the next one writes it.

use core::iter::successors;

use crate::bytecode::field::FieldEntry;
use crate::bytecode::length::PackageLength;
use crate::bytecode::operation::{Argument, MOST_ARGUMENTS, Signature};
use crate::bytecode::token::{STRING, Token};
use crate::foundation::checksum::complement;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{narrow, size};
use crate::foundation::writer::Writer;
use crate::language::document::diagnostic::{Outcome, Problem};
use crate::language::document::program::Location;
use crate::language::grammar::field::unpack_access;
use crate::language::semantics::symbol::Nature;
use crate::language::syntax::tree::{Cell, Finished, Kind, Node, Tree, Visit};
use crate::table::system::header::HEADER_LENGTH;

pub(crate) const HEADER_PARTS: usize = 6;

const CREATOR: [u8; 8] = *b"ACPI\x01\x00\x00\x00";
const CREATOR_POSITION: usize = 28;
const CHECKSUM_POSITION: usize = 9;
const NULL_NAME: u8 = 0x00;

fn suits(kind: Kind, place: Argument) -> bool {
    match place {
        Argument::Fields => matches!(
            kind,
            Kind::Unit | Kind::Gap | Kind::Access | Kind::Connection
        ),
        Argument::Bytes => matches!(kind, Kind::Bytes | Kind::Data),
        _ => match kind {
            Kind::Operation(operation) => operation.fits(place),
            Kind::Call => !matches!(place, Argument::Object | Argument::Elements),
            Kind::Omitted => place == Argument::Target,
            Kind::Integer
            | Kind::Text
            | Kind::Name
            | Kind::Segment
            | Kind::Local
            | Kind::Argument
            | Kind::Revision
            | Kind::Debug => true,
            _ => false,
        },
    }
}

impl<Cells: AsRef<[Cell]> + AsMut<[Cell]>> Tree<'_, Cells> {
    pub(crate) fn arrange(&mut self) -> Outcome<()> {
        let mut step = Some(Visit::Enter(Node::PROGRAM));
        while let Some(current) = step {
            match current {
                Visit::Enter(node) => self.place_children(node)?,
                Visit::Leave(node) => {
                    let size = self
                        .measure(node)
                        .and_then(|size| Ok(u32::try_from(size)?))
                        .map_err(|error| self.problem(node, Problem::Invalid(error)))?;
                    self.set_state(node, size);
                }
            }
            step = self.after(current);
        }
        Ok(())
    }

    fn place_children(&mut self, node: Node) -> Outcome<()> {
        if self.is_external(node) {
            self.complete_external(node);
        }
        let (skipped, mut signature) = match self.kind(node) {
            Kind::Operation(operation) => (0, operation.signature()),
            Kind::Block => (HEADER_PARTS, Signature::new(&[Argument::Terms])),
            Kind::Call => {
                let arguments = self.children(node).count().saturating_sub(1);
                if arguments > MOST_ARGUMENTS.into() {
                    return Err(self.problem(node, Problem::TooManyArguments));
                }
                let signature = Signature::of_method(arguments.try_into().unwrap_or(u8::MAX));
                (0, signature.preceded_by(Argument::Name))
            }
            _ => return Ok(()),
        };
        let mut next = self.child(node, skipped);
        while let Some(child) = next {
            next = self.next(child);
            let place = signature.first();
            let place = place.ok_or_else(|| self.problem(child, Problem::MisplacedTerm))?;
            match (self.kind(child), place) {
                (Kind::Integer, Argument::Target) if self.value(child) == 0 => {
                    self.set_kind(child, Kind::Omitted);
                }
                (Kind::Omitted, Argument::Byte) => self.set_kind(child, Kind::Integer),
                _ => (),
            }
            let is_expected = place == Argument::Name && self.kind(node) != Kind::Call;
            let is_lost = !is_expected && self.is_empty_name(child);
            if is_lost || !suits(self.kind(child), place) {
                return Err(self.problem(child, Problem::MisplacedTerm));
            }
            self.set_place(child, place);
            self.check_arguments(child, place)?;
            if !place.is_list() {
                signature = signature.rest();
            }
        }
        Ok(())
    }

    fn check_arguments(&self, node: Node, place: Argument) -> Outcome<()> {
        let (name, count) = match self.kind(node) {
            Kind::Call => (self.first(node), self.children(node).count()),
            Kind::Name | Kind::Segment
                if !matches!(
                    place,
                    Argument::Name | Argument::Object | Argument::Elements
                ) =>
            {
                (Some(node), 1)
            }
            _ => return Ok(()),
        };
        let nature = name.map_or(Nature::Unknown, |name| Nature::unpack(self.state(name)));
        if nature == Nature::Object && self.kind(node) == Kind::Call {
            return Err(self.problem(node, Problem::NotCallable));
        }
        match nature.arguments() {
            Some(arguments) if usize::from(arguments).saturating_add(1) != count => {
                Err(self.problem(node, Problem::WrongArgumentCount))
            }
            _ => Ok(()),
        }
    }
}

impl<Cells: AsRef<[Cell]>> Tree<'_, Cells> {
    fn is_empty_name(&self, node: Node) -> bool {
        self.kind(node) == Kind::Name && self.range(node).is_empty()
    }

    fn content_length(&self, node: Node) -> usize {
        let children = self.children(node).map(|child| size(self.state(child)));
        children.fold(0, usize::saturating_add)
    }

    fn measure(&self, node: Node) -> Result<usize> {
        let content = self.content_length(node);
        let mut writer = Writer::measuring();
        match self.kind(node) {
            Kind::Block => return Ok(content.saturating_add(HEADER_LENGTH)),
            Kind::Operation(operation) => {
                writer.write(&Token::Operation(operation))?;
                if operation.is_enclosed() {
                    writer.write(&PackageLength::enclosing(content)?)?;
                }
            }
            _ => self.write_leaf(node, &mut writer)?,
        }
        Ok(writer.position().saturating_add(content))
    }

    fn write_leaf(&self, node: Node, writer: &mut Writer<'_>) -> Result<()> {
        let Some(place) = self.place(node) else {
            return Ok(());
        };
        let value = self.value(node);
        let number = || u8::try_from(value);
        match (self.kind(node), place) {
            (Kind::Integer, Argument::Byte) => writer.write(&number()?),
            (Kind::Integer, Argument::Word) => writer.write(&u16::try_from(value)?),
            (Kind::Integer, Argument::DoubleWord) => writer.write(&u32::try_from(value)?),
            (Kind::Integer, _) => writer.write(&Token::Integer(value)),
            (Kind::Text, _) => {
                writer.write(&STRING)?;
                self.characters(node)
                    .try_for_each(|character| writer.write(&character))?;
                writer.write(&0_u8)
            }
            (Kind::Name | Kind::Segment, _) => writer.write(&self.path(node)),
            (Kind::Local, _) => writer.write(&Token::Local(number()?)),
            (Kind::Argument, _) => writer.write(&Token::Argument(number()?)),
            (Kind::Revision, _) => writer.write(&Token::Revision),
            (Kind::Debug, _) => writer.write(&Token::Debug),
            (Kind::Omitted, _) => writer.write(&NULL_NAME),
            (Kind::Bytes | Kind::Data, _) => writer.append(self.bytes(node)),
            (Kind::Unit, _) => writer.write(&FieldEntry::Unit {
                name: self.segment(node),
                bits: u32::try_from(value)?,
            }),
            (Kind::Gap, _) => writer.write(&FieldEntry::Gap {
                bits: u32::try_from(value)?,
            }),
            (Kind::Access, _) => {
                let [kind, attribute, length] = unpack_access(value);
                writer.write(&FieldEntry::Access {
                    kind: kind.into(),
                    attribute: attribute.into(),
                    length,
                })
            }
            (Kind::Connection, _) => {
                let content = self.first(node).ok_or(Error::InvalidInstruction)?;
                if self.kind(content) == Kind::Name {
                    writer.write(&FieldEntry::Connection(self.path(content)))
                } else {
                    writer.write(&FieldEntry::Descriptor(self.bytes(content)))
                }
            }
            (Kind::Call, _) => Ok(()),
            _ => Err(Error::InvalidInstruction),
        }
    }
}

impl Finished<'_, '_> {
    fn write_header(&self, block: Node, writer: &mut Writer<'_>) -> Result<()> {
        let mut parts = self.children(block).skip(1);
        let mut widths = [4, 6, 8].into_iter();
        for position in 1..HEADER_PARTS {
            let part = parts.next().ok_or(Error::InvalidInstruction)?;
            if self.kind(part) == Kind::Text {
                let width = widths.next().unwrap_or_default();
                let end = writer.position().saturating_add(width);
                self.characters(part)
                    .take(width)
                    .try_for_each(|character| writer.write(&character))?;
                writer.fill(0, end.saturating_sub(writer.position()))?;
            } else {
                let value = self.value(part).to_le_bytes();
                let width = if position == 2 { 1 } else { 4 };
                writer.append(value.get(..width).unwrap_or_default())?;
            }
            match position {
                1 => writer.write(&self.state(block))?,
                2 => writer.write(&0_u8)?,
                _ => (),
            }
        }
        let start = self.position(block).saturating_add(CREATOR_POSITION);
        let original = self.source().get(start..).and_then(<[u8]>::first_chunk);
        let creator = original.filter(|_| !self.is_text());
        writer.append(creator.unwrap_or(&CREATOR))
    }

    fn write_term(&self, term: Node, writer: &mut Writer<'_>) -> Result<()> {
        let Kind::Operation(operation) = self.kind(term) else {
            return self.write_leaf(term, writer);
        };
        let start = writer.position();
        writer.write(&Token::Operation(operation))?;
        if operation.is_enclosed() {
            let prefix = writer.position().saturating_sub(start);
            let length = self.state(term).saturating_sub(narrow(prefix));
            writer.write(&PackageLength::new(length)?)?;
        }
        Ok(())
    }

    fn terms(self, block: Node) -> impl Iterator<Item = Node> {
        let first = self.first(block).map(Visit::Enter);
        successors(first, move |step| self.after(*step))
            .take_while(move |step| *step != Visit::Leave(block))
            .filter_map(move |step| match step {
                Visit::Enter(node) => self.place(node).map(|_| node),
                Visit::Leave(_) => None,
            })
    }

    pub(crate) fn locations(self, block: Node) -> impl Iterator<Item = Location> {
        self.terms(block)
            .scan(HEADER_LENGTH, move |position, term| {
                let encoded = *position;
                let length = size(self.state(term)).saturating_sub(self.content_length(term));
                *position = position.saturating_add(length);
                Some(Location {
                    encoded,
                    source: self.position(term),
                })
            })
    }

    pub(crate) fn encode(self, block: Node, writer: &mut Writer<'_>) -> Result<()> {
        writer.nest(writer.position(), |writer| {
            self.write_header(block, writer)?;
            self.terms(block)
                .try_for_each(|term| self.write_term(term, writer))?;
            let checksum = complement(writer.written());
            writer.overwrite(CHECKSUM_POSITION, &[checksum])
        })
    }
}
