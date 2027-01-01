// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// How every node is spelled: as a word, as an operator, or by its children alone.

use crate::bytecode::operation::{Argument, Operation};
use crate::language::grammar::construct::{ASSIGNMENT, Form, negated, symbol, word};
use crate::language::syntax::printer::Printer;
use crate::language::syntax::tree::{Kind, Node};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Style {
    Word(&'static str),
    Call,
    Operator(Expression),
    Negation,
    Alternative,
    Declarations,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Expression {
    pub symbol: &'static str,
    pub form: Form,
    pub target: Option<Node>,
    precedence: u8,
    tightness: u8,
    is_open: bool,
}

impl Printer<'_, '_, '_, '_> {
    pub(crate) fn style(&self, node: Node) -> Style {
        let operation = match self.tree.kind(node) {
            Kind::Operation(operation) => operation,
            Kind::Call => return Style::Call,
            _ => return Style::Word("DefinitionBlock"),
        };
        if self.is_negation(node) {
            return Style::Negation;
        }
        if self.is_alternative(node) {
            return Style::Alternative;
        }
        if self.holds_declarations(node) {
            return Style::Declarations;
        }
        self.expression(node, operation)
            .map_or_else(|| Style::Word(self.word(node, operation)), Style::Operator)
    }

    fn is_negation(&self, node: Node) -> bool {
        let operand = self.tree.first(node).map(|operand| self.tree.kind(operand));
        self.tree.is(node, Operation::LogicalNot)
            && matches!(operand, Some(Kind::Operation(operation)) if negated(operation).is_some())
    }

    fn is_alternative(&self, node: Node) -> bool {
        let tree = &self.tree;
        let is_else = |node: Node| tree.is(node, Operation::Else);
        let condition = tree.first(node).filter(|condition| {
            tree.is(*condition, Operation::If) && !self.holds_declarations(*condition)
        });
        let is_chain = condition.is_some_and(|condition| {
            let second = tree.next(condition);
            second.is_none_or(|second| is_else(second) && tree.next(second).is_none())
        });
        is_else(node) && is_chain && !tree.next(node).is_some_and(is_else)
    }

    pub(crate) fn holds_declarations(&self, node: Node) -> bool {
        let declaration = self.tree.child(node, 1);
        declaration.is_some_and(|first| self.tree.is_external(first))
    }

    fn word(&self, node: Node, operation: Operation) -> &'static str {
        let parent = self.tree.parent(node);
        if parent.is_some_and(|parent| self.is_negation(parent)) {
            return negated(operation).unwrap_or_default();
        }
        if operation == Operation::If && parent.is_some_and(|parent| self.is_alternative(parent)) {
            return "ElseIf";
        }
        word(operation)
    }

    fn expression(&self, node: Node, operation: Operation) -> Option<Expression> {
        if !self.is_symbolic {
            return None;
        }
        let tree = &self.tree;
        let negation = tree.parent(node).filter(|parent| self.is_negation(*parent));
        let form = match operation {
            Operation::Store => Form::Assignment,
            Operation::Index => Form::Brackets,
            Operation::Increment | Operation::Decrement => Form::Postfix,
            Operation::Not | Operation::LogicalNot => Form::Prefix,
            _ if negation.is_some() => Form::Negated,
            _ => Form::Binary,
        };
        let (symbol, tightness) = symbol(operation, form)?;
        let is_given = |child: &Node| tree.kind(*child) != Kind::Omitted;
        let is_target = |child: &Node| tree.place(*child) == Some(Argument::Target);
        let last = tree.last(node);
        let last = last.filter(|last| form == Form::Assignment || is_target(last));
        let remainder = last.and_then(|last| tree.previous(last)).filter(is_target);
        let target = last.filter(is_given);
        let is_statement = tree.place(negation.unwrap_or(node)) == Some(Argument::Terms);
        let is_suitable = match form {
            Form::Postfix => is_statement,
            Form::Brackets => {
                let is_receiver = matches!(
                    tree.place(node),
                    Some(Argument::Target | Argument::SuperName)
                );
                self.is_indexable(tree.first(node)?)
                    && !(is_receiver && target.is_some())
                    && !(is_statement && target.is_none())
            }
            _ => target.is_some() || !is_statement,
        };
        if !is_suitable || remainder.is_some_and(|remainder| is_given(&remainder)) {
            return None;
        }
        let expression = Expression {
            symbol,
            form,
            target,
            precedence: if target.is_some() {
                ASSIGNMENT
            } else {
                tightness
            },
            tightness,
            is_open: last.is_some() && target.is_none(),
        };
        Some(self.compound(node, operation, expression))
    }

    fn compound(&self, node: Node, operation: Operation, expression: Expression) -> Expression {
        let tree = &self.tree;
        let Some((first, target)) = tree.first(node).zip(expression.target) else {
            return expression;
        };
        let last = tree
            .last(first)
            .filter(|_| tree.is(first, Operation::Index));
        let is_assigned = last.is_some_and(|last| tree.kind(last) != Kind::Omitted);
        match symbol(operation, Form::Compound) {
            Some((symbol, tightness)) if !is_assigned && tree.is_same(first, target) => {
                Expression {
                    symbol,
                    form: Form::Compound,
                    target: None,
                    tightness,
                    ..expression
                }
            }
            _ => expression,
        }
    }

    fn is_indexable(&self, node: Node) -> bool {
        match self.tree.kind(node) {
            Kind::Name | Kind::Segment | Kind::Local | Kind::Argument | Kind::Call => true,
            Kind::Operation(operation) => operation == Operation::Dereference,
            _ => false,
        }
    }

    fn operator(&self, node: Node) -> Option<Expression> {
        match self.style(node) {
            Style::Operator(expression) => Some(expression),
            Style::Negation => match self.style(self.tree.first(node)?) {
                Style::Operator(expression) => Some(expression),
                _ => None,
            },
            _ => None,
        }
    }

    pub(crate) fn is_grouped(&self, node: Node) -> bool {
        let parent = self.tree.parent(node);
        let Some(Style::Operator(outer)) = parent.map(|parent| self.style(parent)) else {
            return false;
        };
        let Some(inner) = self.operator(node).filter(|_| outer.target != Some(node)) else {
            return false;
        };
        let is_first = self.tree.previous(node).is_none();
        match outer.form {
            Form::Assignment => inner.is_open,
            Form::Postfix | Form::Brackets => false,
            Form::Prefix => inner.precedence < outer.tightness,
            _ if is_first => inner.precedence < outer.tightness,
            _ => inner.precedence <= outer.tightness,
        }
    }
}
