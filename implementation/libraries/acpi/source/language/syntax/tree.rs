// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The syntax tree both languages share: nodes in supplied memory, walked without recursion.

use core::iter::successors;
use core::num::NonZeroU32;

use crate::bytecode::attribute::MethodFlags;
use crate::bytecode::operation::{Argument, Operation};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{narrow, size, wide};
use crate::foundation::name::{Path, Segment};
use crate::foundation::reader::Reader;
use crate::foundation::slice;
use crate::foundation::writer::Writer;
use crate::language::document::diagnostic::{Diagnostic, Outcome, Problem};
use crate::language::lexicon::literal::Characters;

const WORDS: usize = 10;
const TAG: usize = 0;
const POSITION: usize = 1;
const PARENT: usize = 2;
const FIRST: usize = 3;
const LENGTH: usize = 3;
const NEXT: usize = 4;
const PREVIOUS: usize = 5;
const STATE: usize = 6;
const LINK: usize = 7;
const LOW: usize = 8;
const HIGH: usize = 9;

pub(crate) type Cell = [[u8; 4]; WORDS];

pub(crate) const CELL_SIZE: usize = size_of::<Cell>();

const IS_LEAF: u8 = 0x20;
const BLANK: Segment = Segment::literal(*b"____");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Node(NonZeroU32);

impl Node {
    pub(crate) const PROGRAM: Self = Self(NonZeroU32::MIN);

    pub(crate) const fn index(self) -> u32 {
        self.0.get()
    }

    pub(crate) fn at(index: u64) -> Option<Self> {
        index.try_into().ok().and_then(NonZeroU32::new).map(Self)
    }
}

macro_rules! kinds {
    ($($kind:ident = $code:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Kind {
            Operation(Operation),
            Macro(u16),
            $($kind,)*
        }

        impl Kind {
            const fn pack(self) -> [u8; 4] {
                let (code, [low, high]) = match self {
                    Self::Operation(operation) => (0, [operation.number(), 0]),
                    Self::Macro(index) => (1, index.to_le_bytes()),
                    $(Self::$kind => ($code, [0; 2]),)*
                };
                [code, 0, low, high]
            }

            #[inline]
            fn unpack([code, _, low, high]: [u8; 4]) -> Self {
                match code {
                    0 => Operation::from_number(low).map_or(Self::Omitted, Self::Operation),
                    1 => Self::Macro(u16::from_le_bytes([low, high])),
                    $($code => Self::$kind,)*
                    _ => Self::Omitted,
                }
            }
        }
    };
}

kinds! {
    Program = 0x02,
    Block = 0x03,
    Call = 0x04,
    Connection = 0x05,
    Group = 0x06,
    Function = 0x07,
    Switch = 0x08,
    Case = 0x09,
    Default = 0x0A,
    For = 0x0B,
    Print = 0x0C,
    PrintTo = 0x0D,
    Template = 0x0E,
    RawData = 0x0F,
    Omitted = 0x20,
    Integer = 0x21,
    Text = 0x22,
    Name = 0x23,
    Segment = 0x24,
    Local = 0x25,
    Argument = 0x26,
    Revision = 0x27,
    Debug = 0x28,
    Temporary = 0x29,
    Bytes = 0x2A,
    Data = 0x2B,
    Unit = 0x2C,
    Gap = 0x2D,
    Access = 0x2E,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Visit {
    Enter(Node),
    Leave(Node),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Tree<'source, Cells> {
    source: &'source [u8],
    is_text: bool,
    cells: Cells,
    length: u32,
}

pub(crate) type Finished<'source, 'memory> = Tree<'source, &'memory [Cell]>;

impl<'source, 'memory> Tree<'source, &'memory mut [Cell]> {
    pub(crate) const fn new(
        source: &'source [u8],
        is_text: bool,
        memory: &'memory mut [u8],
    ) -> Self {
        Self {
            source,
            is_text,
            cells: memory.as_chunks_mut().0.as_chunks_mut().0,
            length: 1,
        }
    }

    pub(crate) const fn finish(self) -> Finished<'source, 'memory> {
        Tree {
            source: self.source,
            is_text: self.is_text,
            cells: self.cells,
            length: self.length,
        }
    }
}

impl<'source, Cells: AsRef<[Cell]>> Tree<'source, Cells> {
    pub(crate) const fn source(&self) -> &'source [u8] {
        self.source
    }

    pub(crate) const fn is_text(&self) -> bool {
        self.is_text
    }

    fn words(&self, node: Node) -> &Cell {
        self.cells
            .as_ref()
            .get(size(node.0.get()))
            .unwrap_or(&[[0; 4]; WORDS])
    }

    pub(crate) fn word(&self, node: Node, position: usize) -> u32 {
        let word = self.words(node).get(position);
        word.map_or(0, |word| u32::from_le_bytes(*word))
    }

    pub(crate) fn node(&self, node: Node, position: usize) -> Option<Node> {
        NonZeroU32::new(self.word(node, position)).map(Node)
    }

    pub(crate) fn kind(&self, node: Node) -> Kind {
        let [tag, ..] = self.words(node);
        Kind::unpack(*tag)
    }

    pub(crate) fn is_leaf(&self, node: Node) -> bool {
        let [[code, ..], ..] = self.words(node);
        code & IS_LEAF != 0
    }

    pub(crate) fn is(&self, node: Node, operation: Operation) -> bool {
        self.kind(node) == Kind::Operation(operation)
    }

    pub(crate) fn position(&self, node: Node) -> usize {
        size(self.word(node, POSITION))
    }

    pub(crate) fn problem(&self, node: Node, problem: Problem) -> Diagnostic {
        Diagnostic {
            position: self.position(node),
            problem,
        }
    }

    pub(crate) fn parent(&self, node: Node) -> Option<Node> {
        self.node(node, PARENT)
    }

    pub(crate) fn first(&self, node: Node) -> Option<Node> {
        if self.is_leaf(node) {
            None
        } else {
            self.node(node, FIRST)
        }
    }

    pub(crate) fn last(&self, node: Node) -> Option<Node> {
        self.first(node)
            .and_then(|first| self.node(first, PREVIOUS))
    }

    pub(crate) fn next(&self, node: Node) -> Option<Node> {
        self.node(node, NEXT)
    }

    pub(crate) fn previous(&self, node: Node) -> Option<Node> {
        let previous = self.node(node, PREVIOUS)?;
        self.next(previous).map(|_| previous)
    }

    pub(crate) fn children(&self, node: Node) -> impl Iterator<Item = Node> {
        successors(self.first(node), |child| self.next(*child))
    }

    pub(crate) fn child(&self, node: Node, position: usize) -> Option<Node> {
        self.children(node).nth(position)
    }

    pub(crate) fn state(&self, node: Node) -> u32 {
        self.word(node, STATE)
    }

    pub(crate) fn link(&self, node: Node) -> Option<Node> {
        self.node(node, LINK)
    }

    pub(crate) fn value(&self, node: Node) -> u64 {
        let [.., low, high] = self.words(node);
        u64::from(u32::from_le_bytes(*low)) | u64::from(u32::from_le_bytes(*high)).wrapping_shl(32)
    }

    pub(crate) fn pair(&self, node: Node) -> (Option<Node>, Option<Node>) {
        (self.node(node, LOW), self.node(node, HIGH))
    }

    pub(crate) fn halves(&self, node: Node) -> (u32, u32) {
        (self.word(node, LOW), self.word(node, HIGH))
    }

    pub(crate) fn place(&self, node: Node) -> Option<Argument> {
        let [[_, place, ..], ..] = self.words(node);
        Argument::from_code((*place).into())
    }

    pub(crate) fn integer(&self, node: Node) -> Option<u64> {
        (self.kind(node) == Kind::Integer).then(|| self.value(node))
    }

    pub(crate) fn argument_count(&self, method: Node) -> u8 {
        let flags = self.child(method, 1).map(|flags| self.value(flags));
        let flags = flags.and_then(|flags| flags.try_into().ok());
        MethodFlags::from_bits(flags.unwrap_or_default()).arguments
    }

    pub(crate) fn range(&self, node: Node) -> &'source [u8] {
        let start = size(self.value(node));
        let end = start.saturating_add(size(self.word(node, LENGTH)));
        self.source.get(start..end).unwrap_or_default()
    }

    fn run(&self, node: Node) -> &[u8] {
        let start = size(node.0.get())
            .saturating_add(1)
            .saturating_mul(CELL_SIZE);
        let end = start.saturating_add(size(self.word(node, LENGTH)));
        let bytes = self.cells.as_ref().as_flattened().as_flattened();
        bytes.get(start..end).unwrap_or_default()
    }

    fn extent(&self, node: Node) -> u32 {
        let length = match self.kind(node) {
            Kind::Data => size(self.word(node, LENGTH)),
            _ => 0,
        };
        narrow(length.div_ceil(CELL_SIZE)).saturating_add(1)
    }

    pub(crate) fn bytes(&self, node: Node) -> &[u8] {
        match self.kind(node) {
            Kind::Bytes => self.range(node),
            Kind::Data => self.run(node),
            _ => &[],
        }
    }

    pub(crate) fn characters(&self, node: Node) -> Characters<'source> {
        if self.is_text {
            Characters::spelled(self.range(node))
        } else {
            Characters::plain(self.range(node))
        }
    }

    pub(crate) fn segment(&self, node: Node) -> Segment {
        let [_, _, _, segment, ..] = self.words(node);
        Segment::from_bytes(*segment).unwrap_or(BLANK)
    }

    pub(crate) fn source_path(&self, node: Node) -> Path<'source> {
        let range = self.range(node);
        let path = if self.is_text {
            let text = str::from_utf8(range).map_err(|_| Error::InvalidText);
            text.and_then(Path::parse)
        } else {
            Reader::new(range).read()
        };
        path.unwrap_or(Path::relative(&[]))
    }

    pub(crate) fn path(&self, node: Node) -> Path<'_> {
        let [_, _, _, segment, ..] = self.words(node);
        match self.kind(node) {
            Kind::Segment | Kind::Unit => Path::relative(core::slice::from_ref(segment)),
            _ => self.source_path(node),
        }
    }

    pub(crate) fn after(&self, visit: Visit) -> Option<Visit> {
        match visit {
            Visit::Enter(node) => Some(self.first(node).map_or(Visit::Leave(node), Visit::Enter)),
            Visit::Leave(node) => self
                .next(node)
                .map(Visit::Enter)
                .or_else(|| self.parent(node).map(Visit::Leave)),
        }
    }

    fn is_similar(&self, left: Node, right: Node) -> bool {
        let kind = self.kind(left);
        kind == self.kind(right)
            && match kind {
                Kind::Name | Kind::Segment => self.path(left) == self.path(right),
                Kind::Text => self.characters(left).eq(self.characters(right)),
                Kind::Bytes | Kind::Data => self.bytes(left) == self.bytes(right),
                _ => self.value(left) == self.value(right),
            }
    }

    pub(crate) fn is_same(&self, left: Node, right: Node) -> bool {
        let start = (Visit::Enter(left), Visit::Enter(right));
        successors(Some(start), |(left, right)| {
            self.after(*left).zip(self.after(*right))
        })
        .take_while(|(step, _)| *step != Visit::Leave(left))
        .all(|steps| match steps {
            (Visit::Enter(left), Visit::Enter(right)) => self.is_similar(left, right),
            (Visit::Leave(_), Visit::Leave(_)) => true,
            _ => false,
        })
    }
}

const fn node(index: u32) -> Option<Node> {
    match NonZeroU32::new(index) {
        Some(index) => Some(Node(index)),
        None => None,
    }
}

const fn index(node: Option<Node>) -> u32 {
    match node {
        Some(node) => node.0.get(),
        None => 0,
    }
}

impl<Cells: AsRef<[Cell]> + AsMut<[Cell]>> Tree<'_, Cells> {
    pub(crate) fn set_word(&mut self, node: Node, position: usize, value: u32) {
        let cell = self.cells.as_mut().get_mut(size(node.0.get()));
        if let Some(word) = cell.and_then(|cell| cell.get_mut(position)) {
            *word = value.to_le_bytes();
        }
    }

    pub(crate) fn set_node(&mut self, node: Node, position: usize, value: Option<Node>) {
        self.set_word(node, position, index(value));
    }

    pub(crate) fn reserve(&mut self, count: u32, position: usize) -> Outcome<Node> {
        let end = self.length.saturating_add(count);
        let start = size(self.length);
        let cells = self.cells.as_mut().get_mut(start..size(end));
        let reserved = node(self.length).zip(cells);
        let (node, cells) = reserved.ok_or(Diagnostic {
            position,
            problem: Problem::OutOfMemory,
        })?;
        cells.fill(Cell::default());
        self.length = end;
        Ok(node)
    }

    pub(crate) fn add(&mut self, kind: Kind, position: usize) -> Outcome<Node> {
        let node = self.reserve(1, position)?;
        self.set_kind(node, kind);
        self.set_word(node, POSITION, narrow(position));
        Ok(node)
    }

    pub(crate) fn add_leaf(&mut self, kind: Kind, value: u64, position: usize) -> Outcome<Node> {
        let node = self.add(kind, position)?;
        self.set_value(node, value);
        Ok(node)
    }

    pub(crate) fn add_range(
        &mut self,
        kind: Kind,
        start: usize,
        length: usize,
        position: usize,
    ) -> Outcome<Node> {
        let node = self.add_leaf(kind, wide(start), position)?;
        self.set_word(node, LENGTH, narrow(length));
        Ok(node)
    }

    pub(crate) fn add_segment(
        &mut self,
        kind: Kind,
        segment: Segment,
        position: usize,
    ) -> Outcome<Node> {
        let node = self.add(kind, position)?;
        self.set_segment(node, segment);
        Ok(node)
    }

    pub(crate) fn add_data(
        &mut self,
        position: usize,
        write: impl FnOnce(&Finished<'_, '_>, &mut Writer<'_>) -> Result<()>,
    ) -> Outcome<Node> {
        let node = self.add(Kind::Data, position)?;
        let Self {
            source,
            is_text,
            length,
            ..
        } = *self;
        let (used, free) = self
            .cells
            .as_mut()
            .split_at_mut_checked(size(length))
            .unwrap_or_default();
        let view = Tree {
            source,
            is_text,
            cells: &*used,
            length,
        };
        let mut writer = Writer::new(free.as_flattened_mut().as_flattened_mut());
        write(&view, &mut writer).map_err(|error| Diagnostic::caused_by(error, position))?;
        let written = writer.position();
        self.length = length.saturating_add(narrow(written.div_ceil(CELL_SIZE)));
        self.set_word(node, LENGTH, narrow(written));
        Ok(node)
    }

    pub(crate) fn extend(&mut self, node: Node, bytes: &[u8]) -> Outcome<()> {
        let length = size(self.word(node, LENGTH));
        let start = size(node.0.get())
            .saturating_add(1)
            .saturating_mul(CELL_SIZE)
            .saturating_add(length);
        let end = start.saturating_add(bytes.len());
        let needed = narrow(end.div_ceil(CELL_SIZE));
        self.reserve(needed.saturating_sub(self.length), self.position(node))?;
        let memory = self.cells.as_mut().as_flattened_mut().as_flattened_mut();
        slice::copy(bytes, memory.get_mut(start..end).unwrap_or_default());
        self.set_word(node, LENGTH, narrow(length.saturating_add(bytes.len())));
        Ok(())
    }

    pub(crate) fn settle(&mut self, target: Node, settled: Node) {
        let source = size(settled.0.get())..size(self.length);
        slice::relocate(self.cells.as_mut(), source, size(target.0.get()));
        let count = self.length.saturating_sub(settled.0.get());
        self.length = target.0.get().saturating_add(count);
    }

    pub(crate) fn trim(&mut self, run: Node) {
        self.length = run.0.get().saturating_add(self.extent(run));
    }

    pub(crate) fn discard(&mut self, node: Node) {
        self.remove(node);
        self.length = node.0.get();
    }

    pub(crate) fn set_kind(&mut self, node: Node, kind: Kind) {
        self.set_word(node, TAG, u32::from_le_bytes(kind.pack()));
    }

    pub(crate) fn set_segment(&mut self, node: Node, segment: Segment) {
        self.set_word(node, LENGTH, u32::from_le_bytes(segment.bytes()));
    }

    pub(crate) fn set_state(&mut self, node: Node, state: u32) {
        self.set_word(node, STATE, state);
    }

    pub(crate) fn set_link(&mut self, node: Node, link: Option<Node>) {
        self.set_node(node, LINK, link);
    }

    pub(crate) fn set_value(&mut self, node: Node, value: u64) {
        let [first, second, third, fourth, fifth, sixth, seventh, eighth] = value.to_le_bytes();
        let low = u32::from_le_bytes([first, second, third, fourth]);
        let high = u32::from_le_bytes([fifth, sixth, seventh, eighth]);
        self.set_word(node, LOW, low);
        self.set_word(node, HIGH, high);
    }

    pub(crate) fn set_halves(&mut self, node: Node, low: u32, high: u32) {
        self.set_word(node, LOW, low);
        self.set_word(node, HIGH, high);
    }

    pub(crate) fn set_place(&mut self, node: Node, place: Argument) {
        let [code, _, low, high] = self.kind(node).pack();
        let place = place.code().try_into().unwrap_or_default();
        self.set_word(node, TAG, u32::from_le_bytes([code, place, low, high]));
    }

    pub(crate) fn set_pair(&mut self, node: Node, low: Option<Node>, high: Option<Node>) {
        self.set_node(node, LOW, low);
        self.set_node(node, HIGH, high);
    }

    pub(crate) fn turn_into(&mut self, node: Node, kind: Kind, value: u64) {
        self.set_kind(node, kind);
        self.set_value(node, value);
    }

    pub(crate) fn append(&mut self, parent: Node, child: Node) {
        let first = self.first(parent);
        let last = self.last(parent);
        self.set_node(child, PARENT, Some(parent));
        self.set_node(child, NEXT, None);
        self.set_node(child, PREVIOUS, last.or(Some(child)));
        self.set_node(first.unwrap_or(child), PREVIOUS, Some(child));
        match last {
            Some(last) => self.set_node(last, NEXT, Some(child)),
            None => self.set_node(parent, FIRST, Some(child)),
        }
    }

    pub(crate) fn insert_before(&mut self, place: Node, node: Node) {
        let parent = self.parent(place);
        let before = self.node(place, PREVIOUS);
        self.set_node(node, PARENT, parent);
        self.set_node(node, NEXT, Some(place));
        self.set_node(node, PREVIOUS, before);
        match self.previous(place) {
            Some(previous) => self.set_node(previous, NEXT, Some(node)),
            None => {
                if let Some(parent) = parent {
                    self.set_node(parent, FIRST, Some(node));
                }
            }
        }
        self.set_node(place, PREVIOUS, Some(node));
    }

    pub(crate) fn remove(&mut self, node: Node) {
        let previous = self.previous(node);
        let next = self.next(node);
        let Some(parent) = self.parent(node) else {
            return;
        };
        let before = self.node(node, PREVIOUS);
        match previous {
            Some(previous) => self.set_node(previous, NEXT, next),
            None => self.set_node(parent, FIRST, next),
        }
        if let Some(neighbor) = next.or_else(|| self.first(parent)) {
            self.set_node(neighbor, PREVIOUS, before);
        }
    }

    pub(crate) fn replace(&mut self, place: Node, node: Node) {
        self.insert_before(place, node);
        self.remove(place);
    }

    pub(crate) fn wrap(&mut self, node: Node, wrapper: Node) {
        self.replace(node, wrapper);
        self.append(wrapper, node);
    }

    fn copy(&mut self, original: Node) -> Outcome<Node> {
        let extent = self.extent(original);
        let copy = self.reserve(extent, self.position(original))?;
        let start = size(original.0.get());
        let end = start.saturating_add(size(extent));
        slice::relocate(self.cells.as_mut(), start..end, size(copy.0.get()));
        if !self.is_leaf(copy) {
            self.set_node(copy, FIRST, None);
        }
        Ok(copy)
    }

    pub(crate) fn duplicate(&mut self, original: Node) -> Outcome<Node> {
        let duplicate = self.copy(original)?;
        let mut target = duplicate;
        let mut visit = self.after(Visit::Enter(original));
        while let Some(step) = visit {
            match step {
                Visit::Enter(node) => {
                    let copy = self.copy(node)?;
                    self.append(target, copy);
                    target = copy;
                }
                Visit::Leave(node) if node == original => break,
                Visit::Leave(_) => target = self.parent(target).unwrap_or(duplicate),
            }
            visit = self.after(step);
        }
        Ok(duplicate)
    }
}
