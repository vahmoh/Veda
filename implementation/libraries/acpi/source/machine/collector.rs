// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The tracing garbage collector, which needs no recursion, no memory and moves nothing.

use crate::machine::memory::{Header, Link, Memory, index};
use crate::machine::value::{Block, Slot, Value};

impl Memory<'_> {
    pub(crate) fn begin_collection(&mut self) {
        self.mark_block(self.buckets);
        self.mark_block(self.connections);
        self.mark_slot(Slot::ROOT);
        let mut definition = self.definitions;
        while let Some(block) = definition.present() {
            self.mark_block(block);
            self.mark_slot(self.definition_nodes(block));
            self.mark_slot(self.definition_scope(block));
            definition = self.following_definition(block);
        }
    }

    pub(crate) fn mark(&mut self, value: Value) {
        match value {
            Value::String { block }
            | Value::Buffer { block }
            | Value::Package { block }
            | Value::FieldUnit { group: block, .. }
            | Value::Event { block }
            | Value::Mutex { block }
            | Value::Lock { next: block, .. }
            | Value::Region { block }
            | Value::BufferField { block, .. }
            | Value::Definition { block }
            | Value::LocalReference { block }
            | Value::ElementReference { block, .. }
            | Value::ByteReference { block, .. }
            | Value::Boxed { block } => self.mark_block(block),
            Value::Alias { slot }
            | Value::NodeReference { slot }
            | Value::Owner { first: slot, .. } => self.mark_slot(slot),
            Value::Context { slot, position, .. } | Value::UnresolvedName { slot, position } => {
                self.mark_slot(slot);
                self.mark_code(position);
            }
            Value::Method { start, .. } => self.mark_code(start),
            _ => {}
        }
    }

    pub(crate) fn mark_code(&mut self, position: u32) {
        let mut definition = self.retired;
        while let Some(block) = definition.present() {
            self.charge(1);
            if self.spans_position(block, index(position)) {
                self.mark_block(block);
            }
            definition = self.following_definition(block);
        }
    }

    pub(crate) fn mark_slot(&mut self, slot: Slot) {
        self.mark_block(Block(slot.0));
    }

    pub(crate) fn mark_block(&mut self, block: Block) {
        let flags = self.header(block, Header::Flags);
        if flags & Header::IS_MARKED != 0 {
            return;
        }
        self.set_header(block, Header::Flags, flags | Header::IS_MARKED);
        if flags & (Header::HOLDS_VALUES | Header::IS_NODE) != 0 {
            self.set_header(block, Header::Link, self.marked.0);
            self.marked = block;
        }
    }

    pub(crate) fn finish_collection(&mut self) {
        while let Some(block) = self.marked.present() {
            self.marked = Block(self.header(block, Header::Link));
            if self.header(block, Header::Flags) & Header::IS_NODE != 0 {
                self.mark_neighbors(Slot(block.0));
                continue;
            }
            for position in 0..self.count(block) {
                let element = self.element(block, position);
                self.mark(element.unwrap_or(Value::Uninitialized));
            }
        }
        self.forget_definitions();
        self.sweep();
    }

    fn mark_neighbors(&mut self, slot: Slot) {
        self.mark(self.object(slot));
        for link in [
            Link::Parent,
            Link::FirstChild,
            Link::NextSibling,
            Link::Owned,
        ] {
            self.mark_slot(self.neighbor(slot, link));
        }
    }

    fn forget_definitions(&mut self) {
        let mut retained = Block::NONE;
        let mut definition = self.retired;
        while let Some(block) = definition.present() {
            definition = self.following_definition(block);
            if self.header(block, Header::Flags) & Header::IS_MARKED != 0 {
                self.set_following_definition(block, retained);
                retained = block;
            }
        }
        self.retired = retained;
    }

    fn sweep(&mut self) {
        let mut previous = Block::NONE;
        let mut open: Option<(Block, u32)> = None;
        let mut position = Slot::ROOT.0;
        self.spans = Block::NONE;
        self.charge(index(self.frontier));
        while position < self.frontier {
            let block = Block(position);
            let flags = self.header(block, Header::Flags);
            let span = self.header(block, Header::Span).max(1);
            position = position.saturating_add(span);
            if flags & Header::IS_MARKED == 0 {
                let (start, size) = open.unwrap_or((block, 0));
                open = Some((start, size.saturating_add(span)));
                continue;
            }
            self.set_header(block, Header::Flags, flags & !Header::IS_MARKED);
            if let Some((start, size)) = open.take() {
                self.release_span(start, size, 0);
                if previous == Block::NONE {
                    self.spans = start;
                } else {
                    self.set_header(previous, Header::Link, start.0);
                }
                previous = start;
            }
        }
        if let Some((start, _)) = open {
            self.frontier = start.0;
        }
    }
}
