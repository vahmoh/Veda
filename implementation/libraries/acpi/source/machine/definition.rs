// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The registry of definition blocks: the code of loaded tables and the nodes they created.

use core::iter::successors;

use crate::foundation::error::{Error, Result};
use crate::machine::memory::{CELL_SIZE, Memory};
use crate::machine::namespace::Node;
use crate::machine::state::Machine;
use crate::machine::value::{Block, Slot};

const OWNED: usize = 0;
const FOLLOWING: usize = 1;
const SCOPE: usize = 2;
const IDENTITY: usize = 3;

const IS_INTRODUCED: u32 = 1 << 29;
const LOADED: u32 = 1 << 30;
const STARTING: u32 = 2 << 30;
const STARTED: u32 = 3 << 30;
const PROGRESS: u32 = 3 << 30;

impl Memory<'_> {
    pub(crate) fn allocate_definition(&mut self, length: usize) -> Result<Block> {
        self.allocate_bytes(length.saturating_add(CELL_SIZE))
    }

    pub(crate) fn definition_start(block: Block) -> usize {
        Self::start(block).saturating_add(CELL_SIZE)
    }

    pub(crate) fn definition_bytes(&self, block: Block) -> &[u8] {
        self.bytes(block).get(CELL_SIZE..).unwrap_or_default()
    }

    pub(crate) fn definition_bytes_mut(&mut self, block: Block) -> &mut [u8] {
        self.bytes_mut(block)
            .get_mut(CELL_SIZE..)
            .unwrap_or_default()
    }

    fn prefix(&self, block: Block, position: usize) -> u32 {
        self.word(block.0.wrapping_add(1), position)
    }

    fn set_prefix(&mut self, block: Block, position: usize, value: u32) {
        self.set_word(block.0.wrapping_add(1), position, value);
    }

    pub(crate) fn definition_nodes(&self, block: Block) -> Slot {
        Slot(self.prefix(block, OWNED))
    }

    pub(crate) fn set_definition_nodes(&mut self, block: Block, first: Slot) {
        self.set_prefix(block, OWNED, first.0);
    }

    pub(crate) fn following_definition(&self, block: Block) -> Block {
        Block(self.prefix(block, FOLLOWING))
    }

    pub(super) fn set_following_definition(&mut self, block: Block, following: Block) {
        self.set_prefix(block, FOLLOWING, following.0);
    }

    pub(super) fn definition_scope(&self, block: Block) -> Slot {
        Slot(self.prefix(block, SCOPE) & !(PROGRESS | IS_INTRODUCED))
    }

    fn progress(&self, block: Block) -> u32 {
        self.prefix(block, SCOPE) & PROGRESS
    }

    fn set_progress(&mut self, block: Block, progress: u32) {
        let others = self.prefix(block, SCOPE) & !PROGRESS;
        self.set_prefix(block, SCOPE, others | progress);
    }

    fn is_introduced(&self, block: Block) -> bool {
        self.prefix(block, SCOPE) & IS_INTRODUCED != 0
    }

    pub(crate) fn introduce_definition(&mut self, block: Block) {
        let others = self.prefix(block, SCOPE);
        self.set_prefix(block, SCOPE, others | IS_INTRODUCED);
    }

    pub(crate) fn is_newcomer(&self, block: Block) -> bool {
        self.progress(block) == STARTING && !self.is_introduced(block)
    }

    pub(crate) fn is_unaware(&self, slot: Slot) -> bool {
        let origin = self.origin(slot);
        origin != Block::NONE && self.progress(origin) < STARTING && !self.is_introduced(origin)
    }

    pub(crate) fn is_loaded(&self, block: Block) -> bool {
        self.progress(block) >= LOADED
    }

    pub(crate) fn is_starting(&self, slot: Slot) -> bool {
        self.progress(self.origin(slot)) == STARTING
    }

    pub(crate) fn settle_definition(&mut self, block: Block) {
        self.set_progress(block, LOADED);
    }

    pub(crate) fn has_starting_definitions(&mut self) -> bool {
        self.advance_definitions(STARTING, STARTING)
    }

    pub(crate) fn has_ever_started(&mut self) -> bool {
        self.advance_definitions(STARTED, STARTED) || self.has_starting_definitions()
    }

    pub(crate) fn start_definitions(&mut self) -> bool {
        self.advance_definitions(LOADED, STARTING)
    }

    pub(crate) fn conclude_start(&mut self, is_complete: bool) {
        self.advance_definitions(STARTING, if is_complete { STARTED } else { LOADED });
    }

    fn advance_definitions(&mut self, from: u32, to: u32) -> bool {
        let mut has_advanced = false;
        let mut current = self.definitions;
        while let Some(block) = current.present() {
            self.charge(1);
            if self.progress(block) == from {
                self.set_progress(block, to);
                has_advanced = true;
            }
            current = self.following_definition(block);
        }
        has_advanced
    }

    pub(crate) fn find_definition(&mut self, table: Block, scope: Slot) -> Option<Block> {
        let mut current = self.definitions;
        while let Some(block) = current.present() {
            self.charge(1);
            let is_similar = self.length(block) == self.length(table);
            if is_similar && self.definition_scope(block) == scope {
                self.charge(self.count(table));
                if self.definition_bytes(block) == self.definition_bytes(table) {
                    return Some(block);
                }
            }
            current = self.following_definition(block);
        }
        None
    }

    pub(crate) fn register_definition(&mut self, block: Block, scope: Slot) {
        let identity = self.identify();
        self.set_prefix(block, IDENTITY, identity);
        self.set_prefix(block, SCOPE, scope.0);
        let mut last = Block::NONE;
        let mut current = self.definitions;
        while let Some(definition) = current.present() {
            self.charge(1);
            last = definition;
            current = self.following_definition(definition);
        }
        match last.present() {
            Some(last) => self.set_following_definition(last, block),
            None => self.definitions = block,
        }
    }

    pub(crate) fn retire_definition(&mut self, block: Block) {
        let following = self.following_definition(block);
        if self.definitions == block {
            self.definitions = following;
        }
        let mut current = self.definitions;
        while let Some(definition) = current.present() {
            self.charge(1);
            current = self.following_definition(definition);
            if current == block {
                self.set_following_definition(definition, following);
                break;
            }
        }
        self.set_prefix(block, SCOPE, 0);
        self.set_following_definition(block, self.retired);
        self.retired = block;
    }

    pub(crate) fn search_definition(&mut self, position: usize) -> Option<Block> {
        let mut effort = 0_usize;
        let definition = self
            .definitions_from(self.definitions)
            .chain(self.definitions_from(self.retired))
            .inspect(|_| effort = effort.saturating_add(1))
            .find(|block| self.spans_position(*block, position));
        self.charge(effort);
        definition
    }

    pub(super) fn spans_position(&self, block: Block, position: usize) -> bool {
        let start = Self::start(block);
        (start..=start.saturating_add(self.length(block))).contains(&position)
    }

    fn definitions_from(&self, first: Block) -> impl Iterator<Item = Block> {
        successors(first.present(), |block| {
            self.following_definition(*block).present()
        })
    }

    pub(crate) fn definition(&self, block: Block) -> Definition {
        Definition {
            block: block.0,
            identity: self.prefix(block, IDENTITY),
        }
    }

    pub(crate) fn definition_block(&self, definition: Definition) -> Result<Block> {
        self.definitions_from(self.definitions)
            .find(|block| self.definition(*block) == definition)
            .ok_or(Error::StaleHandle)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Definition {
    block: u32,
    identity: u32,
}

impl Machine<'_> {
    pub fn definitions(&self) -> impl Iterator<Item = Definition> {
        self.memory
            .definitions_from(self.memory.definitions)
            .map(|block| self.memory.definition(block))
    }

    pub fn origin(&self, node: Node) -> Result<Option<Definition>> {
        let origin = self.memory.origin(self.memory.slot(node)?);
        Ok(origin.present().map(|block| self.memory.definition(block)))
    }

    pub fn table(&self, definition: Definition) -> Result<&[u8]> {
        self.memory
            .definition_block(definition)
            .map(|block| self.memory.definition_bytes(block))
    }
}
