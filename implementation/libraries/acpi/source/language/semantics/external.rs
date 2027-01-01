// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Declarations of external objects, kept in a block that no interpreter ever executes.

use crate::bytecode::operation::Operation;
use crate::language::document::diagnostic::Outcome;
use crate::language::semantics::symbol::Nature;
use crate::language::syntax::tree::{Cell, Kind, Node, Tree, Visit};

const UNKNOWN_TYPE: u64 = 0;
const METHOD_TYPE: u64 = 8;

impl<Cells: AsRef<[Cell]>> Tree<'_, Cells> {
    pub(crate) fn is_declaration_block(&self, node: Node) -> bool {
        let mut children = self.children(node);
        let condition = children.next();
        self.is(node, Operation::If)
            && condition.is_some_and(|condition| self.integer(condition) == Some(0))
            && self
                .next(node)
                .is_none_or(|next| !self.is(next, Operation::Else))
            && children.next().is_some_and(|first| self.is_external(first))
            && children.all(|child| self.is_external(child))
    }

    pub(crate) fn is_external(&self, node: Node) -> bool {
        self.is(node, Operation::External)
    }

    fn announcement(&self, external: Node) -> (u64, Option<u64>) {
        let kind = self.child(external, 1);
        let count = self.child(external, 2);
        (
            kind.map_or(UNKNOWN_TYPE, |kind| self.value(kind)),
            count.and_then(|count| self.integer(count)),
        )
    }

    pub(crate) fn announced_nature(&self, external: Node) -> Nature {
        match self.announcement(external) {
            (UNKNOWN_TYPE, None | Some(0)) | (METHOD_TYPE, None) => Nature::Unknown,
            (UNKNOWN_TYPE | METHOD_TYPE, Some(count)) => Nature::Method {
                arguments: count.try_into().unwrap_or(u8::MAX),
            },
            _ => Nature::Object,
        }
    }

    fn completion(&self, external: Node) -> (u64, u64) {
        let (kind, _) = self.announcement(external);
        let (known, _) = self.halves(external);
        let symbol = self.first(external).and_then(|name| self.link(name));
        let nature = match (Nature::unpack(known), symbol) {
            (Nature::Unknown, Some(symbol)) => self.nature(symbol),
            (nature, _) => nature,
        };
        match (kind, nature) {
            (UNKNOWN_TYPE | METHOD_TYPE, Nature::Method { arguments }) => {
                (METHOD_TYPE, arguments.into())
            }
            _ => (kind, 0),
        }
    }

    pub(crate) fn needs_count(&self, external: Node) -> bool {
        let (kind, count) = self.announcement(external);
        count.is_some_and(|count| self.completion(external) != (kind, count))
    }
}

impl<Cells: AsRef<[Cell]> + AsMut<[Cell]>> Tree<'_, Cells> {
    pub(crate) fn gather_declarations(&mut self) -> Outcome<()> {
        let mut step = Some(Visit::Enter(Node::PROGRAM));
        while let Some(current) = step {
            if let Visit::Enter(node) = current
                && !self.is_declaration_block(node)
            {
                self.gather_children(node)?;
            }
            step = self.after(current);
        }
        Ok(())
    }

    fn gather_children(&mut self, node: Node) -> Outcome<()> {
        let mut gathered = None;
        let mut next = self.first(node);
        while let Some(child) = next {
            next = self.next(child);
            if self.is_external(child) {
                let block = match gathered {
                    Some(block) => block,
                    None => self.open_declaration_block(child)?,
                };
                self.remove(child);
                self.append(block, child);
                gathered = Some(block);
            } else if self.is_declaration_block(child) {
                let Some(block) = gathered else {
                    gathered = Some(child);
                    continue;
                };
                let mut declaration = self.child(child, 1);
                while let Some(current) = declaration {
                    declaration = self.next(current);
                    self.append(block, current);
                }
                self.remove(child);
            } else {
                gathered = None;
            }
        }
        Ok(())
    }

    pub(crate) fn complete_external(&mut self, external: Node) {
        let parts = [0, 1, 2].map(|position| self.child(external, position));
        let [Some(name), Some(kind), Some(count)] = parts else {
            return;
        };
        if self.kind(count) != Kind::Omitted {
            return;
        }
        let (announced, arguments) = self.completion(external);
        self.set_value(kind, announced);
        self.turn_into(count, Kind::Integer, arguments);
        if let Some(symbol) = self.link(name)
            && self.nature(symbol) == Nature::Unknown
            && self.declaration(symbol) == Some(external)
        {
            self.set_nature(symbol, self.announced_nature(external));
        }
    }

    fn open_declaration_block(&mut self, first: Node) -> Outcome<Node> {
        let position = self.position(first);
        let block = self.add(Kind::Operation(Operation::If), position)?;
        let condition = self.add_leaf(Kind::Integer, 0, position)?;
        self.append(block, condition);
        self.insert_before(first, block);
        Ok(block)
    }
}
