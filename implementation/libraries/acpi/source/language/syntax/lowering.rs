// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Statements without a machine operation of their own: switches, loops, formatted output.

use crate::bytecode::operation::{MOST_ARGUMENTS, Operation};
use crate::foundation::layout::size;
use crate::foundation::name::Segment;
use crate::language::document::diagnostic::{Diagnostic, Outcome, Problem};
use crate::language::lexicon::lexeme::Symbol;
use crate::language::syntax::parser::{Parser, State};
use crate::language::syntax::tree::{Kind, Node};

const LOCALS: u8 = 8;
const VALUE: u64 = 0;
const FLAG: u64 = 1;
const TEMPORARIES: [Segment; 2] = [Segment::literal(*b"_T_0"), Segment::literal(*b"_T_1")];
const METHOD_PARAMETERS: usize = 2;
const BLOCK_PARAMETERS: usize = 6;
const IS_SERIALIZED: u64 = 0x08;

#[derive(Clone, Copy, Debug)]
enum Subject {
    Stored,
    Moved(Node),
    Repeated(Node),
}

impl Parser<'_, '_> {
    pub(crate) fn enter(&mut self, node: Node, kind: Kind) {
        match kind {
            Kind::Block | Kind::Function | Kind::Operation(Operation::Method) => {
                self.tree.set_link(node, self.method);
                self.tree.set_pair(node, self.enclosure, None);
                self.method = Some(node);
                self.enclosure = None;
            }
            Kind::Switch | Kind::For | Kind::Operation(Operation::While) => {
                self.tree.set_pair(node, self.enclosure, None);
                self.enclosure = Some(node);
            }
            _ => (),
        }
    }

    pub(crate) fn close_scope(&mut self, node: Node, kind: Kind, state: State) -> Outcome<Node> {
        let (enclosure, chain) = self.tree.pair(node);
        self.enclosure = enclosure;
        match kind {
            Kind::Switch => self.close_switch(node, chain, state.has_break),
            Kind::For => self.close_for(node, chain),
            Kind::Operation(Operation::While) => Ok(node),
            _ => {
                self.method = self.tree.link(node);
                self.close_method(node, kind, chain, state.locals)?;
                Ok(node)
            }
        }
    }

    pub(crate) fn occupy(&mut self, local: u8) {
        if let Some(method) = self.method {
            let state = self.state(method);
            let locals = state.locals | 1_u8.wrapping_shl(local.into());
            self.set_state(method, State { locals, ..state });
        }
    }

    pub(crate) fn refuse_after_switch(&self, position: usize) -> Outcome<()> {
        let previous = self.tree.last(self.current);
        match previous {
            Some(previous) if self.state(previous).is_lowered => Err(Diagnostic {
                position,
                problem: Problem::MisplacedElse,
            }),
            _ => Ok(()),
        }
    }

    fn statement(&mut self, operation: Operation, position: usize) -> Outcome<Node> {
        self.leaf(Kind::Operation(operation), 0, position)
    }

    pub(crate) fn leave_loop(&mut self, position: usize) -> Outcome<Option<Node>> {
        let enclosure = self.enclosure;
        let switch = enclosure.filter(|enclosure| self.tree.kind(*enclosure) == Kind::Switch);
        if let Some(switch) = switch {
            while self.eat(Symbol::Semicolon)? {}
            let is_case = matches!(self.tree.kind(self.current), Kind::Case | Kind::Default);
            if is_case && self.is_next(Symbol::CloseBrace) {
                return Ok(None);
            }
            let state = self.state(switch);
            self.set_state(
                switch,
                State {
                    has_break: true,
                    ..state
                },
            );
        }
        self.statement(Operation::Break, position).map(Some)
    }

    pub(crate) fn repeat_loop(&mut self, position: usize) -> Outcome<Node> {
        let repetition = self.statement(Operation::Continue, position)?;
        self.tree.set_link(repetition, Some(repetition));
        self.remember(repetition);
        Ok(repetition)
    }

    fn remember(&mut self, tail: Node) {
        let needs_care =
            |enclosure: &Node| matches!(self.tree.kind(*enclosure), Kind::Switch | Kind::For);
        let Some(enclosure) = self.enclosure.filter(needs_care) else {
            return;
        };
        let (outer, chain) = self.tree.pair(enclosure);
        if let Some(chain) = chain {
            let head = self.tree.link(chain);
            let other = self.tree.link(tail);
            self.tree.set_link(chain, other);
            self.tree.set_link(tail, head);
        }
        self.tree.set_pair(enclosure, outer, Some(tail));
    }

    fn pop(&mut self, chain: &mut Option<Node>) -> Option<Node> {
        let tail = (*chain)?;
        let head = self.tree.link(tail)?;
        if head == tail {
            *chain = None;
        } else {
            let next = self.tree.link(head);
            self.tree.set_link(tail, next);
        }
        Some(head)
    }

    fn close_for(&mut self, node: Node, chain: Option<Node>) -> Outcome<Node> {
        let mut parameters = self.tree.children(node);
        let start = parameters.next();
        let condition = parameters.next();
        let update = parameters.next();
        drop(parameters);
        if let Some(start) = start {
            self.tree.remove(start);
            if self.tree.kind(start) != Kind::Omitted {
                self.tree.insert_before(node, start);
            }
        }
        if let Some(condition) = condition
            && self.tree.kind(condition) == Kind::Omitted
        {
            self.tree.turn_into(condition, Kind::Integer, 1);
        }
        if let Some(update) = update {
            self.tree.remove(update);
            if self.tree.kind(update) != Kind::Omitted {
                let mut chain = chain;
                while let Some(repetition) = self.pop(&mut chain) {
                    let copy = self.tree.duplicate(update)?;
                    self.tree.insert_before(repetition, copy);
                }
                self.tree.append(node, update);
            }
        }
        self.tree.set_kind(node, Kind::Operation(Operation::While));
        Ok(node)
    }

    fn close_switch(&mut self, node: Node, chain: Option<Node>, is_loop: bool) -> Outcome<Node> {
        let position = self.tree.position(node);
        let Some(value) = self.tree.first(node) else {
            return Ok(node);
        };
        let first = self.tree.next(value);
        let holder = self.make(Kind::Operation(Operation::While), &[], position)?;
        let truth = self.tree.add_leaf(Kind::Integer, 1, position)?;
        self.tree.append(holder, truth);
        let subject = self.choose_subject(node, value, first)?;
        self.arrange_cases(holder, first, subject)?;
        if is_loop {
            let end = self.make(Kind::Operation(Operation::Break), &[], position)?;
            self.tree.append(holder, end);
            self.close_switch_loop(node, chain, position)?;
            self.tree.insert_before(node, holder);
            self.repeat_after_switch(node, chain, position)?;
        } else {
            let mut next = self.tree.next(truth);
            while let Some(statement) = next {
                next = self.tree.next(statement);
                self.tree.insert_before(node, statement);
            }
            if let Some(chain) = chain {
                self.remember(chain);
            }
        }
        let last = self.tree.previous(node).unwrap_or(node);
        self.tree.remove(node);
        let state = self.state(last);
        self.set_state(
            last,
            State {
                is_lowered: true,
                ..state
            },
        );
        Ok(last)
    }

    fn make(&mut self, kind: Kind, children: &[Node], position: usize) -> Outcome<Node> {
        let node = self.tree.add(kind, position)?;
        for child in children {
            self.tree.append(node, *child);
        }
        Ok(node)
    }

    fn choose_subject(&mut self, node: Node, value: Node, first: Option<Node>) -> Outcome<Subject> {
        let mut comparisons = 0_usize;
        let mut next = first;
        while let Some(case) = next.filter(|_| comparisons < 2) {
            next = self.tree.next(case);
            let constant = self.tree.first(case);
            comparisons = comparisons.saturating_add(match constant {
                Some(constant) if self.tree.kind(case) == Kind::Case => {
                    if self.is_package(constant) {
                        self.tree.children(constant).skip(1).take(2).count()
                    } else {
                        1
                    }
                }
                _ => 0,
            });
        }
        let is_plain = matches!(
            self.tree.kind(value),
            Kind::Integer | Kind::Text | Kind::Local | Kind::Argument
        );
        if is_plain {
            return Ok(Subject::Repeated(value));
        }
        if comparisons == 1 {
            return Ok(Subject::Moved(value));
        }
        let position = self.tree.position(value);
        let target = self.temporary(VALUE, position)?;
        let store = self.make(
            Kind::Operation(Operation::Store),
            &[value, target],
            position,
        )?;
        self.tree.insert_before(node, store);
        Ok(Subject::Stored)
    }

    fn is_package(&self, node: Node) -> bool {
        matches!(
            self.tree.kind(node),
            Kind::Operation(Operation::Package | Operation::VariablePackage)
        )
    }

    fn arrange_cases(
        &mut self,
        holder: Node,
        first: Option<Node>,
        subject: Subject,
    ) -> Outcome<()> {
        let mut container = holder;
        let mut has_condition = false;
        let mut fallback = None;
        let mut next = first;
        while let Some(case) = next {
            next = self.tree.next(case);
            if self.tree.kind(case) == Kind::Default {
                if fallback.replace(case).is_some() {
                    return Err(self.tree.problem(case, Problem::MisplacedTerm));
                }
                continue;
            }
            self.compare(case, subject)?;
            if has_condition {
                let position = self.tree.position(case);
                let alternative = self.make(Kind::Operation(Operation::Else), &[], position)?;
                self.tree.append(container, alternative);
                container = alternative;
            }
            self.tree.append(container, case);
            has_condition = true;
        }
        let Some(fallback) = fallback else {
            return Ok(());
        };
        if has_condition {
            self.tree
                .set_kind(fallback, Kind::Operation(Operation::Else));
        } else {
            let position = self.tree.position(fallback);
            let truth = self.tree.add_leaf(Kind::Integer, 1, position)?;
            match self.tree.first(fallback) {
                Some(first) => self.tree.insert_before(first, truth),
                None => self.tree.append(fallback, truth),
            }
            self.tree.set_kind(fallback, Kind::Operation(Operation::If));
        }
        self.tree.append(container, fallback);
        Ok(())
    }

    fn compare(&mut self, case: Node, subject: Subject) -> Outcome<()> {
        self.tree.set_kind(case, Kind::Operation(Operation::If));
        let Some(constant) = self.tree.first(case) else {
            return Ok(());
        };
        let position = self.tree.position(constant);
        if !self.is_package(constant) {
            let equality = self
                .tree
                .add(Kind::Operation(Operation::LogicalEqual), position)?;
            self.tree.wrap(constant, equality);
            let subject = self.repeat_subject(subject, position)?;
            self.tree.insert_before(constant, subject);
            return Ok(());
        }
        let mut condition = None;
        let mut next = self.tree.child(constant, 1);
        while let Some(element) = next {
            next = self.tree.next(element);
            let subject = self.repeat_subject(subject, position)?;
            let equality = self.make(
                Kind::Operation(Operation::LogicalEqual),
                &[subject, element],
                position,
            )?;
            condition = Some(match condition {
                None => equality,
                Some(condition) => self.make(
                    Kind::Operation(Operation::LogicalOr),
                    &[condition, equality],
                    position,
                )?,
            });
        }
        match condition {
            Some(condition) => self.tree.replace(constant, condition),
            None => self.tree.turn_into(constant, Kind::Integer, 0),
        }
        Ok(())
    }

    fn repeat_subject(&mut self, subject: Subject, position: usize) -> Outcome<Node> {
        match subject {
            Subject::Stored => self.temporary(VALUE, position),
            Subject::Moved(value) => Ok(value),
            Subject::Repeated(value) => self.tree.duplicate(value),
        }
    }

    fn flag(&mut self, value: u64, position: usize) -> Outcome<Node> {
        let value = self.tree.add_leaf(Kind::Integer, value, position)?;
        let flag = self.temporary(FLAG, position)?;
        self.make(Kind::Operation(Operation::Store), &[value, flag], position)
    }

    fn close_switch_loop(
        &mut self,
        node: Node,
        chain: Option<Node>,
        position: usize,
    ) -> Outcome<()> {
        if chain.is_none() {
            return Ok(());
        }
        let clear = self.flag(0, position)?;
        self.tree.insert_before(node, clear);
        let mut chain = chain;
        while let Some(repetition) = self.pop(&mut chain) {
            let position = self.tree.position(repetition);
            let raise = self.flag(1, position)?;
            self.tree.insert_before(repetition, raise);
            self.tree
                .set_kind(repetition, Kind::Operation(Operation::Break));
        }
        Ok(())
    }

    fn repeat_after_switch(
        &mut self,
        node: Node,
        chain: Option<Node>,
        position: usize,
    ) -> Outcome<()> {
        if chain.is_none() {
            return Ok(());
        }
        if self.enclosure.is_none() {
            return Err(self.tree.problem(node, Problem::MisplacedBreak));
        }
        let repetition = self.make(Kind::Operation(Operation::Continue), &[], position)?;
        self.tree.set_link(repetition, Some(repetition));
        self.remember(repetition);
        let flag = self.temporary(FLAG, position)?;
        let condition = self.make(
            Kind::Operation(Operation::If),
            &[flag, repetition],
            position,
        )?;
        self.tree.insert_before(node, condition);
        Ok(())
    }

    fn temporary(&mut self, number: u64, position: usize) -> Outcome<Node> {
        let leaf = self.tree.add_leaf(Kind::Temporary, number, position)?;
        if let Some(method) = self.method {
            let (enclosure, chain) = self.tree.pair(method);
            self.tree.set_link(leaf, chain);
            self.tree.set_pair(method, enclosure, Some(leaf));
        }
        Ok(leaf)
    }

    fn close_method(
        &mut self,
        node: Node,
        kind: Kind,
        temporaries: Option<Node>,
        locals: u8,
    ) -> Outcome<()> {
        if kind == Kind::Function {
            self.tree.set_kind(node, Kind::Operation(Operation::Method));
            let count = self.tree.child(node, 1);
            let is_excessive = |count: &Node| self.tree.value(*count) > MOST_ARGUMENTS.into();
            if let Some(count) = count.filter(is_excessive) {
                return Err(self.tree.problem(count, Problem::TooManyArguments));
            }
        }
        let is_free = |local: &u8| locals.wrapping_shr((*local).into()) & 1 == 0;
        let mut free = (0..LOCALS).rev().filter(is_free);
        let places = [free.next(), free.next()];
        let mut is_declared = [false; 2];
        let mut next = temporaries;
        while let Some(temporary) = next {
            next = self.tree.link(temporary);
            let number = self.tree.value(temporary);
            let entries = places.iter().zip(&mut is_declared).zip(TEMPORARIES);
            let entry = entries.zip(VALUE..).find(|(_, entry)| *entry == number);
            let Some((((place, is_declared), name), _)) = entry else {
                continue;
            };
            if let Some(local) = place {
                self.tree.turn_into(temporary, Kind::Local, (*local).into());
                continue;
            }
            if !*is_declared {
                self.declare_temporary(node, kind, name)?;
                *is_declared = true;
            }
            self.tree.turn_into(temporary, Kind::Segment, 0);
            self.tree.set_segment(temporary, name);
            let store = self.tree.parent(temporary);
            if let Some(store) = store.filter(|store| self.tree.is(*store, Operation::Store)) {
                self.tree
                    .set_kind(store, Kind::Operation(Operation::CopyObject));
            }
        }
        Ok(())
    }

    fn declare_temporary(&mut self, node: Node, kind: Kind, name: Segment) -> Outcome<()> {
        let position = self.tree.position(node);
        let name = self.tree.add_segment(Kind::Segment, name, position)?;
        let zero = self.tree.add_leaf(Kind::Integer, 0, position)?;
        let declaration = self.make(Kind::Operation(Operation::Name), &[name, zero], position)?;
        let parameters = if kind == Kind::Block {
            BLOCK_PARAMETERS
        } else {
            METHOD_PARAMETERS
        };
        match self.tree.child(node, parameters) {
            Some(first) => self.tree.insert_before(first, declaration),
            None => self.tree.append(node, declaration),
        }
        if let Some(flags) = self.tree.child(node, 1).filter(|_| kind != Kind::Block) {
            let flags_value = self.tree.value(flags) | IS_SERIALIZED;
            self.tree.set_value(flags, flags_value);
        }
        Ok(())
    }

    pub(crate) fn close_print(&mut self, node: Node, kind: Kind) -> Outcome<Node> {
        let position = self.tree.position(node);
        let first = self.tree.first(node);
        let (destination, format) = if kind == Kind::PrintTo {
            (first, first.and_then(|first| self.tree.next(first)))
        } else {
            let console = self.tree.add_leaf(Kind::Debug, 0, position)?;
            (Some(console), first)
        };
        let (Some(destination), Some(format)) = (destination, format) else {
            return Ok(node);
        };
        let mut argument = self.tree.next(format);
        let mut start = size(self.tree.value(format));
        let mut rest = self.tree.range(format);
        let mut joined = None;
        loop {
            let length = rest.iter().position(|byte| *byte == b'%');
            let length = length.unwrap_or(rest.len());
            if length != 0 {
                let piece = self.tree.add_range(Kind::Text, start, length, position)?;
                joined = Some(self.join(joined, piece, position)?);
            }
            start = start.saturating_add(length).saturating_add(2);
            rest = rest.get(length..).unwrap_or_default();
            let Some((specifier, following)) = rest.split_at_checked(2) else {
                if rest.is_empty() {
                    break;
                }
                return Err(self.tree.problem(format, Problem::InvalidEscape));
            };
            rest = following;
            if !matches!(specifier, b"%o" | b"%x" | b"%X" | b"%s") {
                return Err(self.tree.problem(format, Problem::InvalidEscape));
            }
            let Some(value) = argument else {
                return Err(self.tree.problem(format, Problem::TooFewArguments));
            };
            argument = self.tree.next(value);
            if joined.is_none() {
                joined = Some(self.tree.add_range(Kind::Text, start, 0, position)?);
            }
            joined = Some(self.join(joined, value, position)?);
        }
        if let Some(surplus) = argument {
            return Err(self.tree.problem(surplus, Problem::TooManyArguments));
        }
        let value = match joined {
            Some(value) => value,
            None => self.tree.add_range(Kind::Text, start, 0, position)?,
        };
        let store = Kind::Operation(Operation::Store);
        let replacement = self.make(store, &[value, destination], position)?;
        self.tree.replace(node, replacement);
        Ok(replacement)
    }

    fn join(&mut self, joined: Option<Node>, piece: Node, position: usize) -> Outcome<Node> {
        let Some(joined) = joined else {
            return Ok(piece);
        };
        let target = self.tree.add(Kind::Omitted, position)?;
        self.make(
            Kind::Operation(Operation::Concatenate),
            &[joined, piece, target],
            position,
        )
    }
}
