// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Names are looked for in the program itself and in everything around it, the nearest scope first.

use crate::bytecode::decoder::Resolver;
use crate::foundation::name::{Path, Segment};
use crate::language::semantics::symbol::Nature;
use crate::language::syntax::tree::{Cell, Node, Tree};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Names<'tree, 'source, Cells, Around> {
    pub tree: &'tree Tree<'source, Cells>,
    pub around: &'tree Around,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Place {
    Inside(Node),
    Around(u64),
}

impl<Cells: AsRef<[Cell]>, Around: Resolver> Names<'_, '_, Cells, Around> {
    fn step(&self, place: Place, name: Segment) -> Option<Place> {
        let symbol = match place {
            Place::Inside(symbol) => symbol,
            Place::Around(object) => return self.around.child(object, name).map(Place::Around),
        };
        self.tree.find(symbol, name).map(Place::Inside).or_else(|| {
            let counterpart = self.tree.counterpart(symbol)?;
            self.around.child(counterpart, name).map(Place::Around)
        })
    }

    pub(crate) fn search(&self, scope: Node, path: &Path<'_>) -> Option<Place> {
        if let Some(name) = path.lone_segment() {
            let mut scopes = self.tree.scopes(scope);
            return scopes.find_map(|scope| self.step(Place::Inside(scope), name));
        }
        let origin = self.tree.origin(scope, path)?;
        path.segments()
            .try_fold(Place::Inside(origin), |place, name| self.step(place, name))
    }
}

impl<Cells: AsRef<[Cell]>, Around: Resolver> Resolver for Names<'_, '_, Cells, Around> {
    fn parent(&self, object: u64) -> Option<u64> {
        let mut scopes = self.tree.scopes(Node::at(object)?);
        scopes.nth(1).map(|scope| scope.index().into())
    }

    fn child(&self, object: u64, name: Segment) -> Option<u64> {
        let symbol = self.tree.find(Node::at(object)?, name)?;
        Some(symbol.index().into())
    }

    fn arguments(&self, object: u64) -> Option<u8> {
        match self.tree.nature(Node::at(object)?) {
            Nature::Method { arguments } => Some(arguments),
            Nature::Object | Nature::Unknown | Nature::Value => None,
        }
    }

    fn count(&self, scope: u64, method: &Path<'_>) -> Option<u8> {
        match self.search(Node::at(scope)?, method)? {
            Place::Inside(symbol) => self.arguments(symbol.index().into()),
            Place::Around(object) => self.around.arguments(object),
        }
    }
}
