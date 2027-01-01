// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Every name gets its meaning in the order in which machines read a program.

use crate::bytecode::decoder::Resolver;
use crate::bytecode::operation::{Argument, Operation};
use crate::foundation::layout::narrow;
use crate::foundation::name::{Origin, Path};
use crate::language::document::diagnostic::Outcome;
use crate::language::grammar::construct::{List, list};
use crate::language::grammar::resource;
use crate::language::grammar::template::read_label;
use crate::language::semantics::surroundings::{Names, Place};
use crate::language::semantics::symbol::Nature;
use crate::language::syntax::tree::{Cell, Kind, Node, Tree, Visit};

const BITS_PER_BYTE: u32 = 8;

const fn declared_child(operation: Operation) -> Option<usize> {
    match operation {
        Operation::Name
        | Operation::Method
        | Operation::External
        | Operation::Mutex
        | Operation::Event
        | Operation::OperationRegion
        | Operation::DataTableRegion
        | Operation::Device
        | Operation::Processor
        | Operation::PowerResource
        | Operation::ThermalZone => Some(0),
        Operation::Alias => Some(1),
        Operation::CreateBitField
        | Operation::CreateByteField
        | Operation::CreateWordField
        | Operation::CreateDoubleWordField
        | Operation::CreateQuadWordField => Some(2),
        Operation::CreateField => Some(3),
        _ => None,
    }
}

impl<Cells: AsRef<[Cell]>> Tree<'_, Cells> {
    pub(crate) fn declared_name(&self, node: Node) -> Option<Node> {
        match self.kind(node) {
            Kind::Unit => Some(node),
            Kind::Operation(operation) => {
                declared_child(operation).and_then(|position| self.child(node, position))
            }
            _ => None,
        }
    }

    pub(crate) fn is_scope(&self, node: Node) -> bool {
        matches!(self.kind(node), Kind::Operation(operation) if operation.is_scope())
    }

    pub(crate) fn deferred(&self, body: Node) -> Option<Node> {
        Node::at(self.state(body).into())
    }

    fn declared_nature(&self, declaration: Node) -> Nature {
        match self.kind(declaration) {
            Kind::Operation(Operation::Method) => Nature::Method {
                arguments: self.argument_count(declaration),
            },
            Kind::Operation(Operation::External) => self.announced_nature(declaration),
            Kind::Operation(Operation::Alias) => Nature::Unknown,
            _ => Nature::Object,
        }
    }

    fn weight(&self, declaration: Node) -> u8 {
        match self.kind(declaration) {
            Kind::Operation(Operation::External) => 0,
            Kind::Data => 1,
            _ => 2,
        }
    }

    fn outweighs(&self, declaration: Node, symbol: Node) -> bool {
        self.declaration(symbol)
            .is_none_or(|previous| self.weight(previous) < self.weight(declaration))
    }

    fn is_reachable(&self, scope: Node, name: Node, symbol: Node) -> bool {
        let path = self.path(name);
        let is_direct = path.segments().nth(1).is_none();
        let parent = self.enclosing(symbol).filter(|_| !is_direct);
        self.origin(scope, &path).is_some() && parent.is_none_or(|parent| self.is_known(parent))
    }

    fn implied_nature(&self, name: Node) -> Nature {
        let Some(parent) = self.parent(name) else {
            return Nature::Unknown;
        };
        let mut siblings = self.children(parent);
        match self.kind(parent) {
            Kind::Call if self.first(parent) == Some(name) => Nature::Method {
                arguments: siblings.skip(1).count().try_into().unwrap_or(u8::MAX),
            },
            Kind::Operation(operation) => {
                let mut places = operation.signature().arguments();
                match places.find(|_| siblings.next() == Some(name)) {
                    Some(Argument::Name | Argument::Object) => Nature::Unknown,
                    _ => Nature::Value,
                }
            }
            _ => Nature::Value,
        }
    }

    fn locate_tag(&self, scope: Node, name: Node) -> Option<u64> {
        let path = self.source_path(name);
        let count = path.segments().count().checked_sub(1)?;
        let mut segments = path.segments().take(count);
        let origin = self.origin(scope, &path)?;
        let first = segments.next()?;
        let start = if path.origin() == (Origin::Scope { ascent: 0 }) {
            self.find_upwards(origin, first)?
        } else {
            self.find(origin, first)?
        };
        let label = segments.try_fold(start, |scope, segment| self.find(scope, segment))?;
        let descriptor = self.declaration(label)?;
        let bytes = self.bytes(descriptor);
        let (entry, _) = resource::recognize(bytes)?;
        let (low, width) = entry.locate(bytes, path.segments().last()?)?;
        let (_, offset) = self.halves(descriptor);
        let bits = offset.saturating_mul(BITS_PER_BYTE).saturating_add(low);
        let counts_bits = self.parent(name).is_some_and(|parent| {
            self.is(parent, Operation::CreateField) || self.is(parent, Operation::CreateBitField)
        });
        if counts_bits || width < BITS_PER_BYTE {
            Some(bits.into())
        } else {
            Some(bits.wrapping_div(BITS_PER_BYTE).into())
        }
    }
}

impl<Cells: AsRef<[Cell]> + AsMut<[Cell]>> Tree<'_, Cells> {
    pub(crate) fn bind_names(&mut self, around: &impl Resolver) -> Outcome<()> {
        self.set_state(Node::PROGRAM, 0);
        let mut next = Some(Node::PROGRAM);
        while let Some(body) = next {
            self.bind_body(body, around)?;
            next = self.deferred(body);
        }
        self.bind_elements(around)
    }

    fn bind_body(&mut self, body: Node, around: &impl Resolver) -> Outcome<()> {
        let Some(mut scope) = self.link(body) else {
            return Ok(());
        };
        let mut last_method = body;
        let mut step = self.after(Visit::Enter(body));
        while let Some(mut current) = step.filter(|step| *step != Visit::Leave(body)) {
            match current {
                Visit::Enter(node) if self.is_scope(node) => {
                    self.declare_node(scope, node, around)?;
                    if self.is(node, Operation::Method) {
                        self.defer(node, last_method);
                        last_method = node;
                        current = Visit::Leave(node);
                    } else {
                        self.set_pair(node, Some(scope), None);
                        scope = self.link(node).unwrap_or(scope);
                    }
                }
                Visit::Enter(_) => (),
                Visit::Leave(node) if self.is_scope(node) => {
                    scope = self.pair(node).0.unwrap_or(scope);
                }
                Visit::Leave(node) => self.bind_node(scope, node, around)?,
            }
            step = self.after(current);
        }
        Ok(())
    }

    pub(crate) fn defer(&mut self, method: Node, previous: Node) {
        self.set_state(method, self.state(previous));
        self.set_state(previous, method.index());
    }

    pub(crate) fn bind_node(
        &mut self,
        scope: Node,
        node: Node,
        around: &impl Resolver,
    ) -> Outcome<()> {
        if !matches!(self.kind(node), Kind::Name | Kind::Segment) {
            return self.declare_node(scope, node, around);
        }
        let Some(parent) = self.parent(node) else {
            return Ok(());
        };
        let is_first = self.first(parent) == Some(node);
        if self.is(parent, Operation::Scope) && is_first || self.declared_name(parent) == Some(node)
        {
            return Ok(());
        }
        if is_first || list(self.kind(parent)) != List::Elements {
            self.refer(scope, node, around)?;
            self.settle_nature(node);
            return Ok(());
        }
        let (last_element, _) = self.pair(Node::PROGRAM);
        self.set_link(node, last_element);
        self.set_state(node, scope.index());
        self.set_pair(Node::PROGRAM, Some(node), None);
        Ok(())
    }

    pub(crate) fn bind_elements(&mut self, around: &impl Resolver) -> Outcome<()> {
        let (mut next, _) = self.pair(Node::PROGRAM);
        while let Some(name) = next {
            next = self.link(name);
            self.set_link(name, None);
            if let Some(scope) = Node::at(self.state(name).into()) {
                self.refer(scope, name, around)?;
            }
        }
        Ok(())
    }

    fn refer(&mut self, scope: Node, name: Node, around: &impl Resolver) -> Outcome<()> {
        let symbol = self.resolve(scope, name, around)?;
        if let Some(symbol) = symbol.filter(|symbol| self.is_known(*symbol)) {
            self.set_link(name, Some(symbol));
        } else if let Some(offset) = self.locate_tag(scope, name) {
            self.turn_into(name, Kind::Integer, offset);
        }
        Ok(())
    }

    fn resolve(
        &mut self,
        scope: Node,
        name: Node,
        around: &impl Resolver,
    ) -> Outcome<Option<Node>> {
        let names = Names { tree: self, around };
        match names.search(scope, &self.path(name)) {
            Some(Place::Inside(symbol)) => Ok(Some(symbol)),
            Some(Place::Around(_)) => {
                let path = self.source_path(name);
                let position = self.position(name);
                self.enter_scope(scope, &path, position, around).map(Some)
            }
            None => Ok(None),
        }
    }

    fn settle_nature(&mut self, name: Node) {
        let Some(symbol) = self.link(name) else {
            return;
        };
        if self.nature(symbol) == Nature::Unknown {
            let nature = self.implied_nature(name);
            self.set_nature(symbol, nature);
            let declaration = self.declaration(symbol);
            if let Some(external) = declaration.filter(|node| self.is_external(*node)) {
                self.set_halves(external, nature.pack(), 0);
            }
        }
        self.set_state(name, self.nature(symbol).pack());
    }

    pub(crate) fn declare_node(
        &mut self,
        scope: Node,
        node: Node,
        around: &impl Resolver,
    ) -> Outcome<()> {
        if self.is(node, Operation::Buffer) {
            return self.declare_labels(scope, node);
        }
        if self.is(node, Operation::Scope) {
            return self.reopen_scope(scope, node, around);
        }
        let Some(name) = self.declared_name(node) else {
            return Ok(());
        };
        let symbol = self.declare_name(scope, name, around)?;
        self.set_link(node, Some(symbol));
        let home = self.enclosing(symbol).filter(|home| *home != scope);
        if let (Some(home), Some(template)) = (home, self.last(node)) {
            self.declare_labels(home, template)?;
        }
        let is_external = self.is_external(node);
        if is_external {
            self.set_halves(node, self.nature(symbol).pack(), 0);
            self.reveal_ancestors(symbol);
        }
        let is_reachable = self.is_reachable(scope, name, symbol);
        self.set_link(name, is_reachable.then_some(symbol));
        if !self.outweighs(node, symbol) {
            return Ok(());
        }
        self.set_declaration(symbol, node);
        let is_method = matches!(self.nature(symbol), Nature::Method { .. });
        if !(is_external && is_method) {
            self.set_nature(symbol, self.declared_nature(node));
        }
        if let Some(target) = self.first(node).filter(|_| self.is(node, Operation::Alias)) {
            let target = self.resolve(scope, target, around)?;
            self.set_alias(symbol, target);
        }
        Ok(())
    }

    fn declare_name(&mut self, scope: Node, name: Node, around: &impl Resolver) -> Outcome<Node> {
        let position = self.position(name);
        if self.kind(name) == Kind::Name {
            let path = self.source_path(name);
            return self.declare(scope, &path, position, around);
        }
        let segment = self.segment(name);
        self.declare(scope, &Path::from(&segment), position, around)
    }

    fn reopen_scope(&mut self, scope: Node, node: Node, around: &impl Resolver) -> Outcome<()> {
        let Some(name) = self.first(node) else {
            return Ok(());
        };
        let path = self.source_path(name);
        let position = self.position(name);
        let symbol = self.enter_scope(scope, &path, position, around)?;
        self.set_link(node, Some(symbol));
        let is_found = self.origin(scope, &path).is_some() && self.is_known(symbol);
        self.set_link(name, is_found.then_some(symbol));
        Ok(())
    }

    fn reveal_ancestors(&mut self, symbol: Node) {
        let mut hidden = self.enclosing(symbol);
        while let Some(ancestor) = hidden.filter(|ancestor| !self.is_known(*ancestor)) {
            self.set_nature(ancestor, Nature::Object);
            hidden = self.enclosing(ancestor);
        }
    }

    fn declare_labels(&mut self, scope: Node, buffer: Node) -> Outcome<()> {
        let mut offset = 0_u32;
        let mut next = self.first(buffer);
        while let Some(descriptor) = next {
            next = self.next(descriptor);
            if self.kind(descriptor) != Kind::Data {
                continue;
            }
            if let Some(label) = read_label(self, descriptor) {
                let position = self.position(descriptor);
                let symbol = self.declare(scope, &Path::from(&label), position, &())?;
                self.set_link(descriptor, Some(symbol));
                if self.outweighs(descriptor, symbol) {
                    self.set_declaration(symbol, descriptor);
                }
                let (label, _) = self.halves(descriptor);
                self.set_halves(descriptor, label, offset);
            }
            let length = self.bytes(descriptor).len();
            offset = offset.saturating_add(narrow(length));
        }
        Ok(())
    }
}
