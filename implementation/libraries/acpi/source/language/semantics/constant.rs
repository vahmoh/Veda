// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Constant expressions are evaluated wherever the language wants a constant.

use crate::bytecode::arithmetic::evaluate;
use crate::bytecode::operation::Operation;
use crate::language::grammar::construct::{List, list};
use crate::language::syntax::tree::{Cell, Kind, Node, Tree, Visit};

const LOWEST_WIDE_REVISION: u64 = 2;
const NARROW_MASK: u64 = 0xFFFF_FFFF;

impl<Cells: AsRef<[Cell]>> Tree<'_, Cells> {
    pub(crate) fn mask(&self, block: Node) -> u64 {
        let signature = self.child(block, 1);
        let revision = self.child(block, 2);
        let is_root = signature.is_some_and(|signature| self.characters(signature).eq(*b"DSDT"));
        let is_narrow =
            revision.is_some_and(|revision| self.value(revision) < LOWEST_WIDE_REVISION);
        if is_root && is_narrow {
            NARROW_MASK
        } else {
            u64::MAX
        }
    }

    fn is_data(&self, node: Node) -> bool {
        let Some(parent) = self.parent(node) else {
            return false;
        };
        let holds_data =
            self.is(parent, Operation::Name) || list(self.kind(parent)) == List::Elements;
        self.state(parent) != 0 || (holds_data && self.first(parent) != Some(node))
    }
}

impl<Cells: AsRef<[Cell]> + AsMut<[Cell]>> Tree<'_, Cells> {
    pub(crate) fn fold(&mut self, node: Node, mask: u64) {
        let Kind::Operation(operation) = self.kind(node) else {
            return;
        };
        let mut operands = [0; 2];
        let mut free = operands.iter_mut();
        for child in self.children(node) {
            match (self.kind(child), free.next()) {
                (Kind::Omitted, _) | (Kind::Integer, None) => (),
                (Kind::Integer, Some(operand)) => *operand = self.value(child),
                _ => return,
            }
        }
        if let Some(Ok(value)) = evaluate(operation, operands) {
            self.turn_into(node, Kind::Integer, value & mask);
        }
    }

    pub(crate) fn choose_package(&mut self, node: Node) {
        let count = self.first(node).and_then(|count| self.integer(count));
        let is_short = count.is_some_and(|count| count <= u8::MAX.into());
        let operation = if is_short {
            Operation::Package
        } else {
            Operation::VariablePackage
        };
        self.set_kind(node, Kind::Operation(operation));
    }

    pub(crate) fn fold_constants(&mut self) {
        let mut mask = u64::MAX;
        let mut step = Some(Visit::Enter(Node::PROGRAM));
        while let Some(current) = step {
            match current {
                Visit::Enter(node) => {
                    if self.kind(node) == Kind::Block {
                        mask = self.mask(node);
                    }
                    let is_data = self.is_data(node);
                    self.set_state(node, is_data.into());
                }
                Visit::Leave(node) => match self.kind(node) {
                    Kind::Operation(Operation::Package | Operation::VariablePackage) => {
                        self.choose_package(node);
                    }
                    _ if self.state(node) != 0 => self.fold(node, mask),
                    _ => (),
                },
            }
            step = self.after(current);
        }
    }
}
