// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Machine code becomes a syntax tree: every byte is decoded once, bodies of methods last.

use crate::bytecode::decoder::{Decoder, Event, Resolver};
use crate::bytecode::field::FieldEntry;
use crate::bytecode::operation::Operation;
use crate::bytecode::token::Token;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{narrow, size};
use crate::foundation::reader::Reader;
use crate::language::document::diagnostic::{Diagnostic, Outcome};
use crate::language::grammar::field::pack_access;
use crate::language::semantics::surroundings::Names;
use crate::language::syntax::tree::{Cell, Kind, Node, Tree};
use crate::table::system::header::{HEADER_LENGTH, Header};

const FRAMES_SHARE: usize = 8;
const FIELD_FLAGS: u64 = 0x7F;
const MUTEX_LEVEL: u64 = 0x0F;

#[derive(Debug)]
struct Builder<'source, 'memory, 'around, Around> {
    tree: Tree<'source, &'memory mut [Cell]>,
    around: &'around Around,
    current: Node,
}

pub(crate) fn build<'source, 'memory>(
    table: &'source [u8],
    around: &impl Resolver,
    memory: &'memory mut [u8],
) -> Outcome<Tree<'source, &'memory mut [Cell]>> {
    let (header, table) = open(table).map_err(|error| Diagnostic::caused_by(error, 0))?;
    let share = memory.len() / FRAMES_SHARE;
    let (frames, memory) = memory.split_at_mut_checked(share).unwrap_or_default();
    let mut tree = Tree::new(table, false, memory);
    let root = tree.add(Kind::Program, 0)?;
    let scope = tree.found_namespace(around)?;
    let mut builder = Builder {
        tree,
        around,
        current: root,
    };
    let block = builder.open_block(&header)?;
    builder.tree.set_link(block, Some(scope));
    builder.set_extent(block, HEADER_LENGTH, table.len());
    let mut next = Some(block);
    while let Some(body) = next {
        builder.fill(frames, body)?;
        next = builder.tree.deferred(body);
    }
    builder.tree.bind_elements(around)?;
    Ok(builder.tree)
}

fn open(table: &[u8]) -> Result<(Header, &[u8])> {
    let mut reader = Reader::new(table);
    let header: Header = reader.clone().read()?;
    if header.signature.bytes().contains(&0) {
        return Err(Error::SignatureMismatch);
    }
    let table = header.bytes(&mut reader)?.remaining();
    Ok((header, table))
}

const fn reserved_bits(operation: Operation) -> Option<(usize, u64)> {
    match operation {
        Operation::Field | Operation::Mutex => {
            let mask = if matches!(operation, Operation::Field) {
                FIELD_FLAGS
            } else {
                MUTEX_LEVEL
            };
            Some((1, mask))
        }
        Operation::IndexField => Some((2, FIELD_FLAGS)),
        Operation::BankField => Some((3, FIELD_FLAGS)),
        _ => None,
    }
}

impl<'source, Around: Resolver> Builder<'source, '_, '_, Around> {
    fn attach(&mut self, node: Node) -> Node {
        self.tree.append(self.current, node);
        node
    }

    fn leaf(&mut self, kind: Kind, value: u64, position: usize) -> Outcome<Node> {
        let leaf = self.tree.add_leaf(kind, value, position)?;
        Ok(self.attach(leaf))
    }

    fn range(&mut self, kind: Kind, start: usize, length: usize, position: usize) -> Outcome<Node> {
        let range = self.tree.add_range(kind, start, length, position)?;
        Ok(self.attach(range))
    }

    fn open_block(&mut self, header: &Header) -> Outcome<Node> {
        let block = self.leaf(Kind::Block, 0, 0)?;
        self.current = block;
        let identity = &header.identity;
        self.heading(0, 0)?;
        self.heading(0, 4)?;
        self.leaf(Kind::Integer, header.revision.into(), 8)?;
        self.heading(10, 6)?;
        self.heading(16, 8)?;
        self.leaf(Kind::Integer, identity.product_revision.into(), 24)?;
        Ok(block)
    }

    fn heading(&mut self, start: usize, length: usize) -> Outcome<Node> {
        let text = self.tree.source().iter().skip(start).take(length);
        let length = text.take_while(|character| **character != 0).count();
        self.range(Kind::Text, start, length, start)
    }

    fn set_extent(&mut self, body: Node, start: usize, end: usize) {
        self.tree.set_halves(body, narrow(start), narrow(end));
    }

    fn fill(&mut self, frames: &mut [u8], body: Node) -> Outcome<()> {
        let Some(outermost) = self.tree.link(body) else {
            return Ok(());
        };
        let (start, end) = self.tree.halves(body);
        let code = self.tree.source().get(size(start)..size(end));
        let code = Reader::at(code.unwrap_or_default(), size(start));
        let mut decoder = Decoder::new(&code, frames);
        decoder.set_scope(outermost.index().into());
        self.current = body;
        let mut last_method = body;
        loop {
            let start = decoder.position();
            let scope = Node::at(decoder.scope()).unwrap_or(outermost);
            let names = Names {
                tree: &self.tree,
                around: self.around,
            };
            let event = decoder.next(&names);
            let event = event.map_err(|error| Diagnostic::caused_by(error, decoder.position()))?;
            let Some(event) = event else {
                return Ok(());
            };
            let node = self.receive(event, start, decoder.position())?;
            let Some(symbol) = self.bind(node, scope)? else {
                continue;
            };
            if self.tree.is(self.current, Operation::Method) {
                let start = decoder.position();
                decoder.skip();
                self.set_extent(self.current, start, decoder.position());
                self.tree.defer(self.current, last_method);
                last_method = self.current;
            } else {
                decoder.set_scope(symbol.index().into());
            }
        }
    }

    fn receive(&mut self, event: Event<'source>, start: usize, end: usize) -> Outcome<Node> {
        let length = end.saturating_sub(start);
        let content = |bytes: &[u8]| end.saturating_sub(bytes.len());
        match event {
            Event::Begin(operation) => {
                self.current = self.leaf(Kind::Operation(operation), 0, start)?;
                Ok(self.current)
            }
            Event::BeginCall { .. } => {
                self.current = self.leaf(Kind::Call, 0, start)?;
                self.range(Kind::Name, start, length, start)
            }
            Event::End(_) | Event::EndCall => {
                let closed = self.current;
                self.current = self.tree.parent(closed).unwrap_or(closed);
                Ok(closed)
            }
            Event::Token(token) => self.token(token, start, length),
            Event::Field(entry) => match entry {
                FieldEntry::Unit { name, bits } => {
                    let unit = self.tree.add_segment(Kind::Unit, name, start)?;
                    self.tree.set_value(unit, bits.into());
                    Ok(self.attach(unit))
                }
                FieldEntry::Gap { bits } => self.leaf(Kind::Gap, bits.into(), start),
                FieldEntry::Access {
                    kind,
                    attribute,
                    length,
                } => {
                    let parts = [kind.into(), attribute.into(), length];
                    self.leaf(Kind::Access, pack_access(parts), start)
                }
                FieldEntry::Connection(_) => {
                    let start = start.saturating_add(1);
                    self.connect(Kind::Name, start, length.saturating_sub(1))
                }
                FieldEntry::Descriptor(bytes) => {
                    self.connect(Kind::Bytes, content(bytes), bytes.len())
                }
            },
            Event::Bytes(bytes) => self.range(Kind::Bytes, content(bytes), bytes.len(), start),
            Event::Omitted => self.leaf(Kind::Omitted, 0, start),
        }
    }

    fn connect(&mut self, kind: Kind, start: usize, length: usize) -> Outcome<Node> {
        let connection = self.leaf(Kind::Connection, 0, start)?;
        let content = self.tree.add_range(kind, start, length, start)?;
        self.tree.append(connection, content);
        Ok(connection)
    }

    fn token(&mut self, token: Token<'source>, start: usize, length: usize) -> Outcome<Node> {
        let (kind, value) = match token {
            Token::Integer(value) => (Kind::Integer, value),
            Token::String(text) => {
                return self.range(Kind::Text, start.saturating_add(1), text.length(), start);
            }
            Token::Name(_) => return self.range(Kind::Name, start, length, start),
            Token::Local(number) => (Kind::Local, number.into()),
            Token::Argument(number) => (Kind::Argument, number.into()),
            Token::Revision => (Kind::Revision, 0),
            Token::Debug => (Kind::Debug, 0),
            Token::Operation(_) => (Kind::Omitted, 0),
        };
        let leaf = self.leaf(kind, value, start)?;
        if let Kind::Operation(operation) = self.tree.kind(self.current)
            && let Some((position, mask)) = reserved_bits(operation)
            && self.tree.child(self.current, position) == Some(leaf)
        {
            self.tree.set_value(leaf, value & mask);
        }
        Ok(leaf)
    }

    fn bind(&mut self, node: Node, scope: Node) -> Outcome<Option<Node>> {
        let current = self.current;
        if node == current {
            self.tree.set_link(current, Some(scope));
            return Ok(None);
        }
        let last_parameter = usize::from(self.tree.is(current, Operation::Method));
        if self.tree.is_scope(current) && self.tree.child(current, last_parameter) == Some(node) {
            let scope = self.tree.link(current).unwrap_or(scope);
            self.tree.declare_node(scope, current, self.around)?;
            return Ok(self.tree.link(current));
        }
        let content = self.tree.first(node);
        let is_connection = self.tree.kind(node) == Kind::Connection;
        let bound = content.filter(|_| is_connection).unwrap_or(node);
        if !self.tree.is_scope(bound) {
            self.tree.bind_node(scope, bound, self.around)?;
        }
        Ok(None)
    }
}
