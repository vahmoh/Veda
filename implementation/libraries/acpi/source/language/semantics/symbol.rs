// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The names a program declares, in a search tree that takes at most sixty-four steps.

use core::iter::successors;

use crate::bytecode::decoder::Resolver;
use crate::bytecode::operation::MOST_ARGUMENTS;
use crate::foundation::name::{LONGEST_PATH, Origin, Path, Segment};
use crate::language::document::diagnostic::{Diagnostic, Outcome, Problem};
use crate::language::syntax::tree::{Cell, Node, Tree};

const ALIAS: usize = 0;
const SEGMENT: usize = 1;
const PARENT: usize = 2;
const LESSER: usize = 3;
const GREATER: usize = 4;
const DECLARATION: usize = 5;
const ARGUMENTS: usize = 6;
const DEPTH: usize = 7;
const COUNTERPART: [usize; 2] = [8, 9];

const ABSENT: u64 = u64::MAX;

const PREDEFINED: [&[u8; 4]; 8] = [
    b"_GPE", b"_PR_", b"_SB_", b"_SI_", b"_TZ_", b"_GL_", b"_OS_", b"_REV",
];
const INTERFACES: Segment = Segment::literal(*b"_OSI");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Nature {
    Unknown,
    Object,
    Value,
    Method { arguments: u8 },
}

impl From<Option<u8>> for Nature {
    fn from(arguments: Option<u8>) -> Self {
        arguments.map_or(Self::Object, |arguments| Self::Method { arguments })
    }
}

impl Nature {
    pub(crate) const fn arguments(self) -> Option<u8> {
        match self {
            Self::Unknown | Self::Object => None,
            Self::Value => Some(0),
            Self::Method { arguments } => Some(arguments),
        }
    }

    pub(crate) fn pack(self) -> u32 {
        match self {
            Self::Unknown => 0,
            Self::Object => 1,
            Self::Value => 2,
            Self::Method { arguments } => {
                let arguments = arguments.min(MOST_ARGUMENTS);
                u32::from(arguments).saturating_add(3)
            }
        }
    }

    pub(crate) fn unpack(word: u32) -> Self {
        match word {
            0 => Self::Unknown,
            1 => Self::Object,
            2 => Self::Value,
            _ => Self::Method {
                arguments: word.saturating_sub(3).try_into().unwrap_or(u8::MAX),
            },
        }
    }
}

enum Search {
    Found(Node),
    Vacant(Node, usize),
}

fn mix(scope: u32, segment: Segment) -> u64 {
    let segment = u32::from_le_bytes(segment.bytes());
    let mut key = u64::from(scope).wrapping_shl(32) | u64::from(segment);
    key ^= key.wrapping_shr(32);
    key = key.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    key ^= key.wrapping_shr(29);
    key = key.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    key ^ key.wrapping_shr(32)
}

impl<Cells: AsRef<[Cell]>> Tree<'_, Cells> {
    pub(crate) fn root_symbol(&self) -> Option<Node> {
        self.link(Node::PROGRAM)
    }

    fn search(&self, scope: Node, segment: Segment) -> Search {
        let word = u32::from_le_bytes(segment.bytes());
        let mut key = mix(scope.index(), segment);
        let mut current = self.root_symbol().unwrap_or(scope);
        loop {
            if self.word(current, SEGMENT) == word && self.node(current, PARENT) == Some(scope) {
                return Search::Found(current);
            }
            let side = if key & 1 == 0 { LESSER } else { GREATER };
            key = key.wrapping_shr(1);
            match self.node(current, side) {
                Some(next) => current = next,
                None => return Search::Vacant(current, side),
            }
        }
    }

    fn original(&self, symbol: Node) -> Node {
        self.node(symbol, ALIAS).unwrap_or(symbol)
    }

    pub(crate) fn find(&self, scope: Node, segment: Segment) -> Option<Node> {
        match self.search(scope, segment) {
            Search::Found(symbol) => Some(self.original(symbol)),
            Search::Vacant(..) => None,
        }
    }

    pub(crate) fn enclosing(&self, symbol: Node) -> Option<Node> {
        self.node(symbol, PARENT)
    }

    pub(crate) fn scopes(&self, scope: Node) -> impl Iterator<Item = Node> {
        successors(Some(scope), |scope| self.enclosing(*scope))
    }

    pub(crate) fn find_upwards(&self, scope: Node, segment: Segment) -> Option<Node> {
        self.scopes(scope)
            .find_map(|scope| self.find(scope, segment))
    }

    pub(crate) fn origin(&self, scope: Node, path: &Path<'_>) -> Option<Node> {
        match path.origin() {
            Origin::Root => self.root_symbol(),
            Origin::Scope { ascent } => self.scopes(scope).nth(ascent),
        }
    }

    pub(crate) fn nature(&self, symbol: Node) -> Nature {
        Nature::unpack(self.word(symbol, ARGUMENTS))
    }

    pub(crate) fn declaration(&self, symbol: Node) -> Option<Node> {
        self.node(symbol, DECLARATION)
    }

    pub(crate) fn is_known(&self, symbol: Node) -> bool {
        self.declaration(symbol).is_some() || self.nature(symbol) != Nature::Unknown
    }

    pub(crate) fn counterpart(&self, symbol: Node) -> Option<u64> {
        let [low, high] = COUNTERPART.map(|position| u64::from(self.word(symbol, position)));
        let counterpart = low | high.wrapping_shl(32);
        (counterpart != ABSENT).then_some(counterpart)
    }
}

impl<Cells: AsRef<[Cell]> + AsMut<[Cell]>> Tree<'_, Cells> {
    pub(crate) fn found_namespace(&mut self, around: &impl Resolver) -> Outcome<Node> {
        let symbol = self.reserve(1, 0)?;
        self.set_link(Node::PROGRAM, Some(symbol));
        self.predefine(symbol, Nature::Object);
        for name in PREDEFINED {
            let predefined = self.obtain(symbol, Segment::literal(*name), 0, around)?;
            self.predefine(predefined, Nature::Object);
        }
        let interfaces = self.obtain(symbol, INTERFACES, 0, around)?;
        self.predefine(interfaces, Nature::Method { arguments: 1 });
        Ok(symbol)
    }

    fn predefine(&mut self, symbol: Node, nature: Nature) {
        self.set_declaration(symbol, Node::PROGRAM);
        self.set_nature(symbol, nature);
    }

    pub(crate) fn set_declaration(&mut self, symbol: Node, declaration: Node) {
        self.set_node(symbol, DECLARATION, Some(declaration));
    }

    pub(crate) fn set_nature(&mut self, symbol: Node, nature: Nature) {
        self.set_word(symbol, ARGUMENTS, nature.pack());
    }

    pub(crate) fn set_alias(&mut self, symbol: Node, original: Option<Node>) {
        self.set_node(symbol, ALIAS, original);
    }

    fn obtain(
        &mut self,
        scope: Node,
        segment: Segment,
        position: usize,
        around: &impl Resolver,
    ) -> Outcome<Node> {
        let (place, side) = match self.search(scope, segment) {
            Search::Found(symbol) => return Ok(symbol),
            Search::Vacant(place, side) => (place, side),
        };
        let depth = self.word(scope, DEPTH).saturating_add(1);
        if depth > LONGEST_PATH.into() {
            return Err(Diagnostic {
                position,
                problem: Problem::NestedTooDeeply,
            });
        }
        let counterpart = self.counterpart(scope);
        let counterpart = counterpart.and_then(|scope| around.child(scope, segment));
        let symbol = self.reserve(1, position)?;
        self.set_word(symbol, SEGMENT, u32::from_le_bytes(segment.bytes()));
        self.set_node(symbol, PARENT, Some(scope));
        self.set_word(symbol, DEPTH, depth);
        self.set_value(symbol, counterpart.unwrap_or(ABSENT));
        if let Some(object) = counterpart {
            self.set_nature(symbol, around.arguments(object).into());
        }
        self.set_node(place, side, Some(symbol));
        Ok(symbol)
    }

    pub(crate) fn declare(
        &mut self,
        scope: Node,
        path: &Path<'_>,
        position: usize,
        around: &impl Resolver,
    ) -> Outcome<Node> {
        let root = self.root_symbol().unwrap_or(scope);
        let origin = self.origin(scope, path).unwrap_or(root);
        path.segments().try_fold(origin, |scope, segment| {
            self.obtain(self.original(scope), segment, position, around)
        })
    }

    pub(crate) fn enter_scope(
        &mut self,
        scope: Node,
        path: &Path<'_>,
        position: usize,
        around: &impl Resolver,
    ) -> Outcome<Node> {
        let name = path.lone_segment();
        let holder = name.and_then(|name| {
            self.scopes(scope).find(|scope| {
                let counterpart = self.counterpart(*scope);
                self.find(*scope, name).is_some()
                    || counterpart.is_some_and(|object| around.child(object, name).is_some())
            })
        });
        let symbol = self.declare(holder.unwrap_or(scope), path, position, around)?;
        Ok(self.original(symbol))
    }
}
