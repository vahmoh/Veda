// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Whole programs, read from and written as either source text or machine code.

use core::fmt::{self, Display, Formatter, Write};
use core::iter::successors;

use crate::bytecode::decoder::Resolver;
use crate::foundation::error::Error;
use crate::foundation::layout::size;
use crate::foundation::writer::Writer;
use crate::language::document::diagnostic::Diagnostic;
use crate::language::semantics::inspection::inspect;
use crate::language::syntax::builder::build;
use crate::language::syntax::parser;
use crate::language::syntax::printer::print;
use crate::language::syntax::tree::{Cell, Finished, Node, Tree};

#[derive(Clone, Copy, Debug)]
pub struct Program<'source, 'memory> {
    tree: Finished<'source, 'memory>,
}

#[derive(Clone, Copy, Debug)]
pub struct Block<'source, 'memory> {
    tree: Finished<'source, 'memory>,
    node: Node,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Location {
    pub encoded: usize,
    pub source: usize,
}

impl<'source, 'memory> Program<'source, 'memory> {
    pub fn parse(
        source: &'source str,
        names: &impl Resolver,
        memory: &'memory mut [u8],
    ) -> Result<Self, Diagnostic> {
        let mut tree = parser::parse(source, memory)?;
        tree.found_namespace(names)?;
        tree.bind_names(names)?;
        Self::complete(tree)
    }

    pub fn decode(
        table: &'source [u8],
        names: &impl Resolver,
        memory: &'memory mut [u8],
    ) -> Result<Self, Diagnostic> {
        let mut tree = build(table, names, memory)?;
        tree.fold_constants();
        Self::complete(tree)
    }

    fn complete(mut tree: Tree<'source, &'memory mut [Cell]>) -> Result<Self, Diagnostic> {
        tree.gather_declarations()?;
        tree.arrange()?;
        tree.trace();
        Ok(Self {
            tree: tree.finish(),
        })
    }

    pub fn inspect(&self) -> impl Iterator<Item = Diagnostic> + use<'source, 'memory> {
        inspect(self.tree)
    }

    pub fn blocks(&self) -> impl Iterator<Item = Block<'source, 'memory>> + use<'source, 'memory> {
        let tree = self.tree;
        successors(tree.first(Node::PROGRAM), move |node| tree.next(*node))
            .map(move |node| Block { tree, node })
    }
}

impl<'source, 'memory> Block<'source, 'memory> {
    pub fn file_name(&self) -> impl Iterator<Item = char> + use<'source> {
        let name = self.tree.first(self.node);
        let characters = name.map(|name| self.tree.characters(name));
        characters.unwrap_or_default().map(char::from)
    }

    #[must_use]
    pub fn length(&self) -> usize {
        size(self.tree.state(self.node))
    }

    pub fn locations(&self) -> impl Iterator<Item = Location> + use<'source, 'memory> {
        self.tree.locations(self.node)
    }

    pub fn encode(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        self.tree.encode(self.node, writer)
    }
}

impl Display for Program<'_, '_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        for (index, block) in self.blocks().enumerate() {
            if index != 0 {
                formatter.write_char('\n')?;
            }
            Display::fmt(&block, formatter)?;
        }
        Ok(())
    }
}

impl Display for Block<'_, '_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        print(self.tree, self.node, formatter)
    }
}
