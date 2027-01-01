// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Reads machine code as a flat stream of events, without executing, recursing or allocating.

use core::iter::successors;

use crate::bytecode::field::FieldEntry;
use crate::bytecode::length::PackageLength;
use crate::bytecode::operation::{Argument, Operation, Signature};
use crate::bytecode::token::Token;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{size, wide};
use crate::foundation::name::{LONGEST_PATH, Origin, Path, Segment};
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::foundation::writer::Writer;

pub const FRAME_SIZE: usize = 22;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event<'code> {
    Begin(Operation),
    End(Operation),
    BeginCall { method: Path<'code>, arguments: u8 },
    EndCall,
    Token(Token<'code>),
    Field(FieldEntry<'code>),
    Bytes(&'code [u8]),
    Omitted,
}

pub trait Resolver {
    const ROOT: u64 = 0;

    fn parent(&self, object: u64) -> Option<u64>;

    fn child(&self, object: u64, name: Segment) -> Option<u64>;

    fn arguments(&self, object: u64) -> Option<u8>;

    fn locate(&self, scope: u64, path: &Path<'_>) -> Option<u64> {
        let enclosing = |scope| {
            let scopes = successors(Some(scope), |scope| self.parent(*scope));
            scopes.zip(0..=LONGEST_PATH)
        };
        if let Some(name) = path.lone_segment() {
            return enclosing(scope).find_map(|(scope, _)| self.child(scope, name));
        }
        let origin = match path.origin() {
            Origin::Root => Self::ROOT,
            Origin::Scope { ascent } => enclosing(scope).nth(ascent)?.0,
        };
        path.segments()
            .try_fold(origin, |scope, name| self.child(scope, name))
    }

    fn count(&self, scope: u64, method: &Path<'_>) -> Option<u8> {
        let method = self.locate(scope, method)?;
        self.arguments(method)
    }
}

impl Resolver for () {
    fn parent(&self, _: u64) -> Option<u64> {
        None
    }

    fn child(&self, _: u64, _: Segment) -> Option<u64> {
        None
    }

    fn arguments(&self, _: u64) -> Option<u8> {
        None
    }
}

record! {
    struct Frame {
        operation: u16,
        remaining: u32,
        end: u64,
        scope: u64,
    }
}

impl Frame {
    fn of(operation: Option<Operation>, remaining: Signature, end: usize, scope: u64) -> Self {
        Self {
            operation: operation.map_or(0, Operation::encoding),
            remaining: remaining.bits(),
            end: wide(end),
            scope,
        }
    }

    fn operation(&self) -> Option<Operation> {
        Operation::from_encoding(self.operation)
    }

    const fn remaining(&self) -> Signature {
        Signature::from_bits(self.remaining)
    }

    fn end(&self) -> usize {
        size(self.end)
    }
}

#[derive(Debug)]
pub struct Decoder<'code, 'memory> {
    code: &'code [u8],
    origin: usize,
    position: usize,
    base: Frame,
    frames: &'memory mut [[u8; FRAME_SIZE]],
    depth: usize,
}

impl<'code, 'memory> Decoder<'code, 'memory> {
    #[must_use]
    pub fn new(code: &Reader<'code>, memory: &'memory mut [u8]) -> Self {
        let content = code.remaining();
        let list = Signature::new(&[Argument::Terms]);
        Self {
            code: content,
            origin: code.position(),
            position: 0,
            base: Frame::of(None, list, content.len(), 0),
            frames: memory.as_chunks_mut().0,
            depth: 0,
        }
    }

    #[must_use]
    pub const fn position(&self) -> usize {
        self.origin.saturating_add(self.position)
    }

    #[must_use]
    pub const fn depth(&self) -> usize {
        self.depth
    }

    #[must_use]
    pub fn scope(&self) -> u64 {
        self.frame().scope
    }

    pub fn set_scope(&mut self, scope: u64) {
        let frame = self.frame();
        self.set_frame(Frame { scope, ..frame });
    }

    pub fn skip(&mut self) {
        let frame = self.frame();
        self.position = frame.end();
        self.set_frame(Frame {
            remaining: 0,
            ..frame
        });
    }

    pub fn next(&mut self, resolver: &impl Resolver) -> Result<Option<Event<'code>>> {
        loop {
            let frame = self.frame();
            let Some(argument) = frame.remaining().first() else {
                return Ok(self.close(frame));
            };
            let is_list = matches!(
                argument,
                Argument::Terms | Argument::Elements | Argument::Fields
            );
            let is_open = self.position < frame.end();
            if !is_list || !is_open {
                self.set_frame(Frame {
                    remaining: frame.remaining().rest().bits(),
                    ..frame
                });
            }
            if !is_list || is_open {
                return self.decode(argument, frame, resolver).map(Some);
            }
        }
    }

    fn frame(&self) -> Frame {
        let position = self.depth.checked_sub(1);
        let frame = position.and_then(|position| self.frames.get(position));
        frame.map_or(self.base, |bytes| {
            Reader::new(bytes).read().unwrap_or_default()
        })
    }

    fn set_frame(&mut self, frame: Frame) {
        let position = self.depth.checked_sub(1);
        let current = position.and_then(|position| self.frames.get_mut(position));
        match current {
            Some(bytes) => Writer::new(bytes).write(&frame).unwrap_or_default(),
            None => self.base = frame,
        }
    }

    fn open(&mut self, frame: Frame) -> Result<()> {
        if self.depth >= self.frames.len() {
            return Err(Error::InsufficientSpace);
        }
        self.depth = self.depth.saturating_add(1);
        self.set_frame(frame);
        Ok(())
    }

    fn close(&mut self, frame: Frame) -> Option<Event<'code>> {
        self.depth = self.depth.checked_sub(1)?;
        Some(frame.operation().map_or(Event::EndCall, Event::End))
    }

    fn reader(&self, end: usize) -> Reader<'code> {
        let code = self.code.get(self.position..end).unwrap_or_default();
        Reader::at(code, self.position())
    }

    fn decode(
        &mut self,
        argument: Argument,
        frame: Frame,
        resolver: &impl Resolver,
    ) -> Result<Event<'code>> {
        let mut reader = self.reader(frame.end());
        let event = match argument {
            Argument::Byte => Event::Token(Token::Integer(reader.read::<u8>()?.into())),
            Argument::Word => Event::Token(Token::Integer(reader.read::<u16>()?.into())),
            Argument::DoubleWord => Event::Token(Token::Integer(reader.read::<u32>()?.into())),
            Argument::Name => {
                let name = reader.read()?;
                self.enter(&name, frame, resolver);
                Event::Token(Token::Name(name))
            }
            Argument::Fields => Event::Field(reader.read()?),
            Argument::Bytes => Event::Bytes(reader.rest()),
            Argument::Target if reader.remaining().first() == Some(&0) => {
                reader.skip(1)?;
                Event::Omitted
            }
            _ => {
                let token = reader.read()?;
                let start = reader.position().saturating_sub(self.origin);
                return self.begin(argument, token, start, resolver);
            }
        };
        self.position = reader.position().saturating_sub(self.origin);
        Ok(event)
    }

    fn enter(&mut self, name: &Path<'_>, frame: Frame, resolver: &impl Resolver) {
        if frame.operation().is_some_and(Operation::is_scope) {
            self.set_frame(Frame {
                remaining: frame.remaining().rest().bits(),
                scope: resolver.locate(frame.scope, name).unwrap_or(frame.scope),
                ..frame
            });
        }
    }

    fn begin(
        &mut self,
        argument: Argument,
        token: Token<'code>,
        start: usize,
        resolver: &impl Resolver,
    ) -> Result<Event<'code>> {
        let frame = self.frame();
        let (operation, remaining, event) = match token {
            Token::Operation(operation) if operation.fits(argument) => (
                Some(operation),
                operation.signature(),
                Event::Begin(operation),
            ),
            Token::Operation(_) => return Err(self.reader(self.code.len()).invalid_structure()),
            Token::Name(method) if !matches!(argument, Argument::Object | Argument::Elements) => {
                let Some(arguments) = resolver.count(frame.scope, &method) else {
                    self.position = start;
                    return Ok(Event::Token(token));
                };
                let event = Event::BeginCall { method, arguments };
                (None, Signature::of_method(arguments), event)
            }
            _ => {
                self.position = start;
                return Ok(Event::Token(token));
            }
        };
        let mut end = frame.end();
        let mut position = start;
        if operation.is_some_and(Operation::is_enclosed) {
            let code = self.code.get(start..end).unwrap_or_default();
            let mut reader = Reader::at(code, self.origin.saturating_add(start));
            let content = PackageLength::open(&mut reader)?;
            position = content.position().saturating_sub(self.origin);
            end = reader.position().saturating_sub(self.origin);
        }
        self.open(Frame::of(operation, remaining, end, frame.scope))?;
        self.position = position;
        Ok(event)
    }
}
