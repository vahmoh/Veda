// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The machine's entire state in one supplied slice: a heap of data blocks and named nodes.

use core::fmt::{self, Debug, Formatter};

use crate::foundation::error::{Error, Result};
use crate::foundation::layout::wide;
use crate::foundation::slice;
use crate::machine::value::{Block, Cell, Slot, Value};

pub(crate) const CELL_SIZE: usize = size_of::<Cell>();

const LARGE_SPAN: u32 = 64;

pub(crate) struct Memory<'memory> {
    pub(super) cells: &'memory mut [Cell],
    pub(super) frontier: u32,
    pub(super) spans: Block,
    pub(super) marked: Block,
    pub(super) buckets: Block,
    pub(super) population: u32,
    identities: u32,
    pub(super) fuel: u64,
    pub(crate) definitions: Block,
    pub(super) retired: Block,
    pub(crate) connections: Block,
}

impl Debug for Memory<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Memory")
            .field("cells", &self.cells.len())
            .field("nodes", &self.population)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Header {
    Length,
    Flags,
    Link,
    Span,
}

impl Header {
    pub(super) const HOLDS_VALUES: u32 = 1;
    pub(super) const IS_MARKED: u32 = 2;
    pub(super) const IS_OWNED: u32 = 4;
    pub(super) const IS_NODE: u32 = 8;
    pub(super) const IS_LINKED: u32 = 16;
    pub(super) const IS_TEMPORARY: u32 = 32;
    pub(super) const DEPTH_SHIFT: u32 = 8;

    const fn position(self) -> usize {
        match self {
            Self::Length => 0,
            Self::Flags => 1,
            Self::Link => 2,
            Self::Span => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    Identity,
    Flags,
    Segment,
    Parent,
    Collision,
    FirstChild,
    NextSibling,
    PreviousSibling,
    Owned,
    Owner,
}

impl Link {
    const VALUE_CELL: u32 = 2;

    const fn place(self) -> (u32, usize) {
        match self {
            Self::Identity => (0, 0),
            Self::Flags => (0, 1),
            Self::Segment => (1, 0),
            Self::Parent => (1, 1),
            Self::Collision => (1, 2),
            Self::FirstChild => (1, 3),
            Self::NextSibling => (3, 0),
            Self::PreviousSibling => (3, 1),
            Self::Owned => (3, 2),
            Self::Owner => (3, 3),
        }
    }
}

#[inline]
pub(crate) fn index(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

#[inline]
pub(crate) fn offset(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl<'memory> Memory<'memory> {
    pub(crate) fn new(memory: &'memory mut [u8]) -> Self {
        let misalignment = memory.as_ptr().align_offset(CELL_SIZE).min(memory.len());
        let (_, aligned) = memory
            .split_at_mut_checked(misalignment)
            .unwrap_or_default();
        let (cells, _) = aligned.as_chunks_mut();
        let count = cells.len().min(index(u32::MAX) / CELL_SIZE);
        let cells = cells.get_mut(..count).unwrap_or_default();
        let nothing = cells.iter_mut().take(index(Slot::ROOT.0));
        nothing.for_each(|cell| *cell = Cell::default());
        Self {
            cells,
            frontier: Slot::ROOT.0,
            spans: Block::NONE,
            marked: Block::NONE,
            buckets: Block::NONE,
            population: 0,
            identities: 0,
            fuel: 0,
            definitions: Block::NONE,
            retired: Block::NONE,
            connections: Block::NONE,
        }
    }

    #[inline]
    pub(crate) const fn code(&self) -> &[u8] {
        self.cells.as_flattened()
    }

    #[inline]
    pub(crate) fn cell(&self, cell: u32) -> &Cell {
        self.cells.get(index(cell)).unwrap_or(&[0; CELL_SIZE])
    }

    #[inline]
    pub(crate) fn set_cell(&mut self, cell: u32, content: Cell) {
        if let Some(target) = self.cells.get_mut(index(cell)) {
            *target = content;
        }
    }

    #[inline]
    pub(crate) fn value(&self, cell: u32) -> Value {
        Value::unpack(self.cell(cell))
    }

    #[inline]
    pub(crate) fn set_value(&mut self, cell: u32, value: Value) {
        self.set_cell(cell, value.pack());
    }

    #[inline]
    pub(super) fn word(&self, cell: u32, position: usize) -> u32 {
        let word = self
            .cells
            .get(index(cell))
            .and_then(|cell| cell.as_chunks().0.get(position));
        word.map_or(0, |word| u32::from_le_bytes(*word))
    }

    #[inline]
    pub(super) fn set_word(&mut self, cell: u32, position: usize, value: u32) {
        let cell = self.cells.get_mut(index(cell));
        if let Some(word) = cell.and_then(|cell| cell.as_chunks_mut().0.get_mut(position)) {
            *word = value.to_le_bytes();
        }
    }

    pub(super) fn header(&self, block: Block, field: Header) -> u32 {
        self.word(block.0, field.position())
    }

    pub(super) fn set_header(&mut self, block: Block, field: Header, value: u32) {
        self.set_word(block.0, field.position(), value);
    }

    #[inline]
    pub(crate) fn charge(&mut self, work: usize) {
        self.fuel = self.fuel.saturating_sub(wide(work));
    }

    pub(crate) fn identify(&mut self) -> u32 {
        self.identities = self.identities.wrapping_add(1).max(1);
        self.identities
    }

    pub(crate) const fn latest_identity(&self) -> u32 {
        self.identities
    }

    fn unclaimed(&self) -> u32 {
        offset(self.cells.len()).saturating_sub(self.frontier)
    }

    fn reserve(&mut self, span: u32) -> Result<Block> {
        if span <= LARGE_SPAN || self.unclaimed() < span {
            while let Some(block) = self.spans.present() {
                let available = self.header(block, Header::Span);
                let next = self.header(block, Header::Link);
                self.spans = Block(next);
                if let Some(excess) = available.checked_sub(span) {
                    if excess != 0 {
                        self.spans = Block(block.0.saturating_add(span));
                        self.release_span(self.spans, excess, next);
                    }
                    return Ok(block);
                }
            }
        }
        if self.unclaimed() < span {
            return Err(Error::MemoryExhausted);
        }
        let block = Block(self.frontier);
        self.frontier = self.frontier.saturating_add(span);
        Ok(block)
    }

    pub(super) fn release_span(&mut self, block: Block, span: u32, next: u32) {
        self.set_header(block, Header::Flags, 0);
        self.set_header(block, Header::Link, next);
        self.set_header(block, Header::Span, span);
    }

    pub(super) fn allocate(&mut self, length: usize, flags: u32) -> Result<Block> {
        let length = u32::try_from(length).map_err(|_| Error::MemoryExhausted)?;
        let payload = length.div_ceil(offset(CELL_SIZE));
        let block = self.reserve(payload.saturating_add(1))?;
        self.charge(index(payload));
        let start = block.0.saturating_add(1);
        if let Some(cells) = self
            .cells
            .get_mut(index(start)..index(start.saturating_add(payload)))
        {
            cells.fill(Cell::default());
        }
        self.set_header(block, Header::Length, length);
        self.set_header(block, Header::Flags, flags);
        self.set_header(block, Header::Span, payload.saturating_add(1));
        Ok(block)
    }

    pub(crate) fn allocate_bytes(&mut self, length: usize) -> Result<Block> {
        self.allocate(length, 0)
    }

    pub(crate) fn allocate_values(&mut self, count: usize) -> Result<Block> {
        self.allocate(count.saturating_mul(CELL_SIZE), Header::HOLDS_VALUES)
    }

    pub(crate) fn allocate_from(&mut self, content: &[u8]) -> Result<Block> {
        let block = self.allocate_bytes(content.len())?;
        slice::copy(content, self.bytes_mut(block));
        Ok(block)
    }

    pub(crate) fn allocate_copy(&mut self, source: usize, length: usize) -> Result<Block> {
        let block = self.allocate_bytes(length)?;
        self.copy(source, Self::start(block), length);
        Ok(block)
    }

    #[inline]
    pub(crate) fn start(block: Block) -> usize {
        index(block.0).saturating_add(1).saturating_mul(CELL_SIZE)
    }

    #[inline]
    pub(crate) fn length(&self, block: Block) -> usize {
        index(self.header(block, Header::Length))
    }

    pub(crate) fn bytes(&self, block: Block) -> &[u8] {
        let start = Self::start(block);
        self.code()
            .get(start..start.saturating_add(self.length(block)))
            .unwrap_or_default()
    }

    pub(crate) fn bytes_mut(&mut self, block: Block) -> &mut [u8] {
        let start = Self::start(block);
        let end = start.saturating_add(self.length(block));
        self.cells
            .as_flattened_mut()
            .get_mut(start..end)
            .unwrap_or_default()
    }

    #[inline]
    pub(crate) fn byte(&self, position: usize) -> u8 {
        self.code().get(position).copied().unwrap_or_default()
    }

    pub(crate) fn copy(&mut self, source: usize, target: usize, length: usize) {
        self.charge(length / CELL_SIZE);
        let source = source..source.saturating_add(length);
        slice::relocate(self.cells.as_flattened_mut(), source, target);
    }

    pub(crate) fn disjoint(&mut self, shared: Block, exclusive: Block) -> (&[u8], &mut [u8]) {
        let [shared, exclusive] = [shared, exclusive].map(|block| {
            let start = Self::start(block);
            start..start.saturating_add(self.length(block))
        });
        match self
            .cells
            .as_flattened_mut()
            .get_disjoint_mut([shared, exclusive])
        {
            Ok([shared, exclusive]) => (shared, exclusive),
            Err(_) => (&[], &mut []),
        }
    }

    #[inline]
    pub(crate) fn count(&self, block: Block) -> usize {
        self.length(block) / CELL_SIZE
    }

    pub(crate) fn element(&self, block: Block, position: usize) -> Option<Value> {
        let cell = block.0.saturating_add(1).saturating_add(offset(position));
        (position < self.count(block)).then(|| self.value(cell))
    }

    pub(crate) fn elements<const COUNT: usize>(&self, block: Block) -> [Value; COUNT] {
        let start = index(block.0).saturating_add(1);
        let cells = self
            .cells
            .get(start..start.saturating_add(self.count(block)))
            .and_then(<[Cell]>::first_chunk::<COUNT>);
        cells.map_or([Value::Uninitialized; COUNT], |cells| {
            cells.each_ref().map(Value::unpack)
        })
    }

    pub(crate) fn set_element(
        &mut self,
        block: Block,
        position: usize,
        value: Value,
    ) -> Result<()> {
        if position >= self.count(block) {
            return Err(Error::IndexOutOfBounds);
        }
        self.set_value(
            block.0.saturating_add(1).saturating_add(offset(position)),
            value,
        );
        Ok(())
    }

    #[inline]
    pub(crate) fn own(&mut self, value: Value) -> Result<Value> {
        match value {
            Value::String { block } | Value::Buffer { block } | Value::Package { block } => {
                self.own_block(value, block)
            }
            _ => Ok(value),
        }
    }

    fn own_block(&mut self, value: Value, block: Block) -> Result<Value> {
        if self.header(block, Header::Flags) & Header::IS_OWNED == 0 {
            self.claim(value);
            return Ok(value);
        }
        self.duplicate(value)
    }

    #[inline]
    pub(crate) fn claim(&mut self, value: Value) {
        if let Value::String { block } | Value::Buffer { block } | Value::Package { block } = value
        {
            let flags = self.header(block, Header::Flags);
            self.set_header(block, Header::Flags, flags | Header::IS_OWNED);
        }
    }

    fn duplicate(&mut self, value: Value) -> Result<Value> {
        let mut pending = Block::NONE;
        let duplicate = self.duplicate_one(value, &mut pending)?;
        while let Some(package) = pending.present() {
            pending = Block(self.header(package, Header::Link));
            for position in 0..self.count(package) {
                let element = self
                    .element(package, position)
                    .unwrap_or(Value::Uninitialized);
                let duplicate = self.duplicate_one(element, &mut pending)?;
                self.set_element(package, position, duplicate)?;
            }
        }
        Ok(duplicate)
    }

    fn duplicate_one(&mut self, value: Value, pending: &mut Block) -> Result<Value> {
        let (source, flags) = match value {
            Value::String { block } | Value::Buffer { block } => (block, Header::IS_OWNED),
            Value::Package { block } => (block, Header::IS_OWNED | Header::HOLDS_VALUES),
            _ => return Ok(value),
        };
        let length = self.length(source);
        let block = self.allocate(length, flags)?;
        self.copy(Self::start(source), Self::start(block), length);
        Ok(match value {
            Value::String { .. } => Value::String { block },
            Value::Buffer { .. } => Value::Buffer { block },
            _ => {
                self.set_header(block, Header::Link, pending.0);
                *pending = block;
                Value::Package { block }
            }
        })
    }

    pub(crate) const fn capacity(&self) -> usize {
        self.cells.len().saturating_mul(CELL_SIZE)
    }

    pub(crate) fn available(&self) -> usize {
        let mut cells = self.unclaimed();
        let mut span = self.spans;
        while let Some(block) = span.present() {
            cells = cells.saturating_add(self.header(block, Header::Span));
            span = Block(self.header(block, Header::Link));
        }
        index(cells).saturating_mul(CELL_SIZE)
    }

    #[inline]
    pub(crate) fn link(&self, slot: Slot, link: Link) -> u32 {
        let (cell, position) = link.place();
        self.word(slot.0.wrapping_add(cell), position)
    }

    #[inline]
    pub(crate) fn set_link(&mut self, slot: Slot, link: Link, value: u32) {
        let (cell, position) = link.place();
        self.set_word(slot.0.wrapping_add(cell), position, value);
    }

    #[inline]
    pub(crate) fn neighbor(&self, slot: Slot, link: Link) -> Slot {
        Slot(self.link(slot, link))
    }

    #[inline]
    pub(crate) fn object(&self, slot: Slot) -> Value {
        self.value(slot.0.wrapping_add(Link::VALUE_CELL))
    }

    #[inline]
    pub(crate) fn set_object(&mut self, slot: Slot, value: Value) {
        self.set_value(slot.0.wrapping_add(Link::VALUE_CELL), value);
    }
}
