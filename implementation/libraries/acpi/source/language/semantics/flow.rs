// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// How control moves through methods: jumps, paths that end and variables that get values.

use crate::bytecode::operation::{Argument, Operation};
use crate::language::syntax::tree::{Cell, Kind, Node, Tree, Visit};

const VARIABLES: u32 = 0x7FFF;
const ENDS: u32 = 1 << 16;
const IS_LEFT: u32 = 1 << 17;
const FIRST_ARGUMENT: u32 = 8;

#[derive(Clone, Copy, Debug, Default)]
struct Flow {
    method: Option<Node>,
    cycle: Option<Node>,
    facts: u32,
}

const fn single(number: u32) -> u32 {
    1_u32.wrapping_shl(number)
}

impl<Cells: AsRef<[Cell]>> Tree<'_, Cells> {
    fn facts(&self, node: Node) -> u32 {
        let (_, facts) = self.halves(node);
        facts
    }

    fn variable(&self, node: Node) -> Option<u32> {
        let (number, _) = self.halves(node);
        match self.kind(node) {
            Kind::Local => Some(single(number)),
            Kind::Argument => Some(single(number.saturating_add(FIRST_ARGUMENT))),
            _ => None,
        }
    }

    pub(crate) fn condition(&self, alternative: Node) -> Option<Node> {
        self.previous(alternative)
            .filter(|previous| self.is(*previous, Operation::If))
    }

    pub(crate) fn ends(&self, node: Node) -> bool {
        let is_closed = |node: Node| self.facts(node) & ENDS != 0;
        match self.kind(node) {
            Kind::Operation(Operation::Return) => true,
            Kind::Operation(Operation::Break | Operation::Continue) => self.link(node).is_some(),
            Kind::Operation(Operation::Else) => {
                is_closed(node) && self.condition(node).is_some_and(is_closed)
            }
            Kind::Operation(Operation::While) => {
                let condition = self
                    .first(node)
                    .and_then(|condition| self.integer(condition));
                condition.is_some_and(|value| value != 0) && self.facts(node) & IS_LEFT == 0
            }
            _ => false,
        }
    }

    pub(crate) fn always_returns(&self, method: Node) -> bool {
        self.facts(method) & ENDS != 0
    }

    fn needs_value(&self, node: Node) -> bool {
        match self.place(node) {
            Some(Argument::Term) => true,
            Some(Argument::SuperName) => {
                let parent = self.parent(node);
                parent.is_some_and(|parent| !self.is(parent, Operation::Store))
            }
            _ => false,
        }
    }

    fn depends_on_itself(&self, node: Node) -> bool {
        let first = self.parent(node).and_then(|parent| self.first(parent));
        first.is_some_and(|first| first != node && self.variable(first) == self.variable(node))
    }

    pub(crate) fn lacks_value(&self, node: Node) -> bool {
        self.variable(node).is_some_and(|variable| {
            let is_assigned = |cycle| cycle == node || self.facts(cycle) & variable != 0;
            self.needs_value(node) && !self.link(node).is_some_and(is_assigned)
        })
    }
}

impl<Cells: AsRef<[Cell]> + AsMut<[Cell]>> Tree<'_, Cells> {
    fn set_facts(&mut self, node: Node, facts: u32) {
        let (low, _) = self.halves(node);
        self.set_halves(node, low, facts);
    }

    pub(crate) fn trace(&mut self) {
        let mut flow = Flow::default();
        let mut step = Some(Visit::Enter(Node::PROGRAM));
        while let Some(current) = step {
            match current {
                Visit::Enter(node) => self.trace_start(node, &mut flow),
                Visit::Leave(node) => self.trace_end(node, &mut flow),
            }
            step = self.after(current);
        }
    }

    fn trace_start(&mut self, node: Node, flow: &mut Flow) {
        match self.kind(node) {
            Kind::Block => *flow = Flow::default(),
            Kind::Operation(Operation::Method) => {
                let Some(flags) = self.child(node, 1) else {
                    return;
                };
                self.set_link(flags, flow.cycle);
                self.set_pair(node, flow.method, None);
                self.set_facts(node, flow.facts);
                let arguments = single(self.argument_count(node).into()).saturating_sub(1);
                *flow = Flow {
                    method: Some(node),
                    cycle: None,
                    facts: arguments.saturating_mul(single(FIRST_ARGUMENT)),
                };
            }
            Kind::Operation(Operation::Else) => {
                let facts = self.condition(node).map(|condition| self.facts(condition));
                self.set_facts(node, flow.facts & VARIABLES);
                flow.facts &= !VARIABLES | facts.unwrap_or(VARIABLES);
            }
            Kind::Operation(Operation::While) => {
                let outermost = flow.cycle.and_then(|cycle| self.pair(cycle).0);
                self.set_pair(node, outermost.or(Some(node)), None);
                self.set_link(node, flow.cycle);
            }
            Kind::Operation(Operation::Continue) => self.set_link(node, flow.cycle),
            Kind::Operation(Operation::Break) => {
                self.set_link(node, flow.cycle);
                let is_reached = !self.previous(node).is_some_and(|node| self.ends(node));
                if let Some(cycle) = flow.cycle.filter(|_| is_reached) {
                    self.set_facts(cycle, self.facts(cycle) | IS_LEFT);
                }
            }
            Kind::Operation(Operation::Return) => self.set_link(node, flow.method),
            Kind::Local | Kind::Argument => self.trace_variable(node, flow),
            _ => (),
        }
    }

    fn trace_variable(&mut self, node: Node, flow: &mut Flow) {
        let variable = self.variable(node).unwrap_or_default();
        let outermost = flow.cycle.and_then(|cycle| self.pair(cycle).0);
        let is_assigned = flow.facts & variable != 0;
        self.set_link(node, if is_assigned { Some(node) } else { outermost });
        flow.facts |= variable;
        if let Some(cycle) = outermost
            && !self.needs_value(node)
            && !self.depends_on_itself(node)
        {
            self.set_facts(cycle, self.facts(cycle) | variable);
        }
    }

    fn trace_end(&mut self, node: Node, flow: &mut Flow) {
        let facts = self.facts(node);
        match self.kind(node) {
            Kind::Operation(Operation::Method) => {
                let (method, _) = self.pair(node);
                let flags = self.child(node, 1);
                let outside = Flow {
                    method,
                    cycle: flags.and_then(|flags| self.link(flags)),
                    facts,
                };
                self.set_facts(node, flow.facts);
                *flow = outside;
            }
            Kind::Operation(Operation::If | Operation::Else) => {
                if facts & ENDS != 0 {
                    flow.facts &= !VARIABLES;
                }
                flow.facts |= facts & VARIABLES;
            }
            Kind::Operation(Operation::While) => {
                let outermost = self.pair(node).0.unwrap_or(node);
                flow.facts |= self.facts(outermost) & VARIABLES;
                flow.cycle = self.link(node);
            }
            _ => (),
        }
        let Some(parent) = self.parent(node) else {
            return;
        };
        if self.previous(node).is_none() {
            match self.kind(parent) {
                Kind::Operation(Operation::If) => self.set_facts(parent, flow.facts & VARIABLES),
                Kind::Operation(Operation::While) => flow.cycle = Some(parent),
                _ => (),
            }
        }
        if self.ends(node) {
            if Some(parent) == flow.method {
                flow.facts |= ENDS;
            } else {
                self.set_facts(parent, self.facts(parent) | ENDS);
            }
        }
    }
}
