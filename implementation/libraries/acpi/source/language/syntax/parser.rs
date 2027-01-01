// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Source text becomes a syntax tree in one loop: open terms are ancestors of the current one.

use crate::bytecode::operation::{Argument, MOST_ARGUMENTS, Operation};
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Error;
use crate::foundation::layout::wide;
use crate::foundation::name::Path;
use crate::language::document::diagnostic::{Diagnostic, Outcome, Problem};
use crate::language::grammar::construct::{
    self, ASSIGNMENT, Absence, Construct, Counting, Expectation, Form, List, Number, Operator,
    PREFIX, Parameter, TIGHTEST,
};
use crate::language::grammar::resource;
use crate::language::lexicon::lexeme::{Lexeme, Lexer, Symbol};
use crate::language::lexicon::literal::Characters;
use crate::language::lexicon::vocabulary;
use crate::language::syntax::tree::{Cell, Kind, Node, Tree};

const HEADER_TEXTS: [(usize, usize, usize); 3] = [(1, 4, 4), (3, 0, 6), (4, 0, 8)];

enumeration! {
    pub(crate) enum Phase: u8 {
        Parameters = 0,
        List = 1,
        Infix = 2,
        Group = 3,
        Bracket = 4,
        Arguments = 5,
        Chain = 6,
    }
}

bits! {
    pub(crate) struct State: u32 {
        phase: Phase = 0..=2,
        is_constant: bool = 3,
        is_symbolic: bool = 4,
        is_lowered: bool = 5,
        has_break: bool = 6,
        detail: u8 = 8..=15,
        locals: u8 = 16..=23,
    }
}

#[derive(Debug)]
pub(crate) struct Parser<'source, 'memory> {
    pub(crate) tree: Tree<'source, &'memory mut [Cell]>,
    pub(crate) current: Node,
    pub(crate) enclosure: Option<Node>,
    pub(crate) method: Option<Node>,
    pub(crate) lexeme: Lexeme<'source>,
    pub(crate) start: usize,
    lexer: Lexer<'source>,
    mask: u64,
}

pub(crate) fn parse<'source, 'memory>(
    source: &'source str,
    memory: &'memory mut [u8],
) -> Outcome<Tree<'source, &'memory mut [Cell]>> {
    if u32::try_from(source.len()).is_err() {
        return Err(Diagnostic {
            position: 0,
            problem: Problem::Invalid(Error::ValueOutOfRange),
        });
    }
    let mut tree = Tree::new(source.as_bytes(), true, memory);
    let root = tree.add(Kind::Program, 0)?;
    let mut parser = Parser {
        tree,
        current: root,
        enclosure: None,
        method: None,
        lexeme: Lexeme::End,
        start: 0,
        lexer: Lexer::new(source),
        mask: u64::MAX,
    };
    parser.set_state(
        root,
        State {
            phase: Phase::List,
            ..State::default()
        },
    );
    parser.advance()?;
    let mut settled = None;
    while settled.is_some() || parser.current != root || parser.lexeme != Lexeme::End {
        settled = match settled {
            Some(node) => parser.settle(node)?,
            None => parser.proceed()?,
        };
    }
    Ok(parser.tree)
}

impl<'source> Parser<'source, '_> {
    pub(crate) fn advance(&mut self) -> Outcome<()> {
        (self.start, self.lexeme) = self.lexer.next()?;
        Ok(())
    }

    pub(crate) fn is_next(&self, symbol: Symbol) -> bool {
        self.lexeme == Lexeme::Symbol(symbol)
    }

    pub(crate) fn eat(&mut self, symbol: Symbol) -> Outcome<bool> {
        let is_next = self.is_next(symbol);
        if is_next {
            self.advance()?;
        }
        Ok(is_next)
    }

    pub(crate) fn expect(&mut self, symbol: Symbol) -> Outcome<()> {
        if self.eat(symbol)? {
            Ok(())
        } else {
            Err(self.problem(Problem::Expected(symbol.spelling())))
        }
    }

    pub(crate) const fn problem(&self, problem: Problem) -> Diagnostic {
        Diagnostic {
            position: self.start,
            problem,
        }
    }

    pub(crate) fn state(&self, node: Node) -> State {
        State::from_bits(self.tree.state(node))
    }

    pub(crate) fn set_state(&mut self, node: Node, state: State) {
        let bits = state.to_bits().unwrap_or_default();
        self.tree.set_state(node, bits);
    }

    pub(crate) fn attach(&mut self, node: Node) -> Node {
        self.tree.append(self.current, node);
        node
    }

    pub(crate) fn leaf(&mut self, kind: Kind, value: u64, position: usize) -> Outcome<Node> {
        let leaf = self.tree.add_leaf(kind, value, position)?;
        Ok(self.attach(leaf))
    }

    pub(crate) fn open(
        &mut self,
        kind: Kind,
        phase: Phase,
        detail: u8,
        position: usize,
    ) -> Outcome<Node> {
        let is_constant = self.is_constant();
        let node = self.leaf(kind, 0, position)?;
        self.set_state(
            node,
            State {
                phase,
                is_constant,
                detail,
                ..State::default()
            },
        );
        self.current = node;
        Ok(node)
    }

    fn wrap(
        &mut self,
        node: Node,
        operation: Operation,
        phase: Phase,
        detail: u8,
    ) -> Outcome<Node> {
        let is_constant = self.is_constant();
        let wrapper = self.tree.add(Kind::Operation(operation), self.start)?;
        self.tree.wrap(node, wrapper);
        self.set_state(
            wrapper,
            State {
                phase,
                is_constant,
                detail,
                ..State::default()
            },
        );
        self.current = wrapper;
        Ok(wrapper)
    }

    fn leave(&mut self, node: Node) {
        self.current = self.tree.parent(node).unwrap_or(node);
    }

    fn is_constant(&self) -> bool {
        let state = self.state(self.current);
        let kind = self.tree.kind(self.current);
        state.is_constant
            || match state.phase {
                Phase::Parameters => matches!(
                    construct::parameter(kind, state.detail).map(|parameter| parameter.expectation),
                    Some(Expectation::Data | Expectation::Number(_))
                ),
                Phase::List => {
                    matches!(construct::list(kind), List::Elements | List::Numbers { .. })
                }
                _ => false,
            }
    }

    fn proceed(&mut self) -> Outcome<Option<Node>> {
        let node = self.current;
        let state = self.state(node);
        match state.phase {
            Phase::Parameters => self.argument(node, state),
            Phase::List => self.item(node),
            _ => self.operand(),
        }
    }

    fn operand(&mut self) -> Outcome<Option<Node>> {
        let position = self.start;
        match self.lexeme {
            Lexeme::Integer(value) => {
                self.advance()?;
                self.leaf(Kind::Integer, value, position).map(Some)
            }
            Lexeme::Text(_) => self.text().map(Some),
            Lexeme::Word(word) => self.word(word),
            Lexeme::Symbol(Symbol::OpenParenthesis) => {
                self.advance()?;
                self.open(Kind::Group, Phase::Group, 0, position)?;
                Ok(None)
            }
            Lexeme::Symbol(symbol) => match construct::operator(symbol) {
                Some(Operator {
                    operation,
                    form: Form::Prefix,
                    ..
                }) => {
                    self.advance()?;
                    self.open(Kind::Operation(operation), Phase::Infix, PREFIX, position)?;
                    Ok(None)
                }
                _ => Err(self.problem(Problem::Expected("a term"))),
            },
            Lexeme::End => Err(self.problem(Problem::Expected("a term"))),
        }
    }

    fn word(&mut self, word: &'source str) -> Outcome<Option<Node>> {
        let position = self.start;
        self.advance()?;
        let is_applied = self.is_next(Symbol::OpenParenthesis);
        if is_applied
            && self.accepts_descriptors()
            && let Some((index, _)) = resource::find(word)
        {
            return self.begin(Kind::Macro(index), position);
        }
        let leaf = match construct::find(word) {
            Some(Construct::Integer(value)) => (Kind::Integer, value),
            Some(Construct::Local(number)) => {
                self.occupy(number);
                (Kind::Local, number.into())
            }
            Some(Construct::Argument(number)) => (Kind::Argument, number.into()),
            Some(Construct::Debug) => (Kind::Debug, 0),
            Some(Construct::Revision) => (Kind::Revision, 0),
            Some(Construct::Term(Kind::Operation(Operation::Break))) => {
                return self.leave_loop(position);
            }
            Some(Construct::Term(Kind::Operation(Operation::Continue))) => {
                return self.repeat_loop(position).map(Some);
            }
            Some(Construct::Term(kind)) if is_applied || is_bare(kind) => {
                return self.begin(kind, position);
            }
            Some(Construct::Negation(operation)) if is_applied => {
                let negation = Kind::Operation(Operation::LogicalNot);
                self.open(negation, Phase::Infix, TIGHTEST, position)?;
                return self.begin(Kind::Operation(operation), position);
            }
            Some(Construct::ElseIf) if is_applied => {
                let alternative = Kind::Operation(Operation::Else);
                self.refuse_after_switch(position)?;
                self.open(alternative, Phase::Chain, 0, position)?;
                return self.begin(Kind::Operation(Operation::If), position);
            }
            Some(Construct::Notation(notation)) if is_applied => {
                return self.notation(notation, position).map(Some);
            }
            _ => return self.reference(word, position),
        };
        self.leaf(leaf.0, leaf.1, position).map(Some)
    }

    fn accepts_descriptors(&self) -> bool {
        let state = self.state(self.current);
        let kind = self.tree.kind(self.current);
        kind == Kind::Connection
            || (state.phase == Phase::List && construct::list(kind) == List::Descriptors)
    }

    fn reference(&mut self, word: &str, position: usize) -> Outcome<Option<Node>> {
        let name = self.name(word, position)?;
        if !self.eat(Symbol::OpenParenthesis)? {
            return Ok(Some(name));
        }
        let is_constant = self.is_constant();
        let call = self.tree.add(Kind::Call, position)?;
        self.tree.wrap(name, call);
        if self.eat(Symbol::CloseParenthesis)? {
            return Ok(Some(call));
        }
        self.set_state(
            call,
            State {
                phase: Phase::Arguments,
                is_constant,
                ..State::default()
            },
        );
        self.current = call;
        Ok(None)
    }

    fn name(&mut self, word: &str, position: usize) -> Outcome<Node> {
        let name = construct::name(word).filter(|name| Path::parse(name).is_ok());
        let name = name.ok_or(Diagnostic {
            position,
            problem: Problem::InvalidName,
        })?;
        let prefix = word.len().saturating_sub(name.len());
        let start = position.saturating_add(prefix);
        let name = self
            .tree
            .add_range(Kind::Name, start, name.len(), position)?;
        Ok(self.attach(name))
    }

    fn text(&mut self) -> Outcome<Node> {
        let Lexeme::Text(text) = self.lexeme else {
            return Err(self.problem(Problem::Expected("a text")));
        };
        if !Characters::spelled(text.as_bytes()).is_valid() {
            return Err(self.problem(Problem::InvalidEscape));
        }
        let position = self.start;
        let start = position.saturating_add(1);
        self.advance()?;
        let text = self
            .tree
            .add_range(Kind::Text, start, text.len(), position)?;
        Ok(self.attach(text))
    }

    fn begin(&mut self, kind: Kind, position: usize) -> Outcome<Option<Node>> {
        if kind == Kind::Operation(Operation::Else) {
            self.refuse_after_switch(position)?;
        }
        if is_rewritten(kind) && self.state(self.current).phase != Phase::List {
            return Err(Diagnostic {
                position,
                problem: Problem::MisplacedTerm,
            });
        }
        let node = self.open(kind, Phase::Parameters, 0, position)?;
        self.enter(node, kind);
        if self.eat(Symbol::OpenParenthesis)? {
            Ok(None)
        } else {
            self.complete_parameters(node)
        }
    }

    fn argument(&mut self, node: Node, state: State) -> Outcome<Option<Node>> {
        let is_absent = self.is_next(Symbol::Comma) || self.is_next(Symbol::CloseParenthesis);
        match construct::parameter(self.tree.kind(node), state.detail) {
            Some(parameter) if is_absent => {
                self.omit(parameter)?;
                self.separate(node)
            }
            Some(parameter) => self.supply(node, parameter),
            None if state.detail == 0 && self.eat(Symbol::CloseParenthesis)? => {
                self.complete_parameters(node)
            }
            None => Err(self.problem(Problem::TooManyArguments)),
        }
    }

    fn supply(&mut self, node: Node, parameter: Parameter) -> Outcome<Option<Node>> {
        let position = self.start;
        match (parameter.expectation, self.lexeme) {
            (Expectation::Number(number), Lexeme::Word(word)) => {
                let Some(value) = vocabulary::value(number.vocabulary, word) else {
                    return self.operand();
                };
                self.advance()?;
                self.number(number, value, position)?;
            }
            (Expectation::Name, Lexeme::Word(word)) => {
                self.advance()?;
                self.name(word, position)?;
            }
            (Expectation::Name, _) => return Err(self.problem(Problem::Expected("a name"))),
            (Expectation::Text, _) => drop(self.text()?),
            (Expectation::Types(counting), _) => {
                let count = self.types()?;
                match counting {
                    Counting::Unused => (),
                    Counting::Separate => drop(self.leaf(Kind::Integer, count, position)?),
                    Counting::Merged => self.merge_count(node, count, position)?,
                }
            }
            _ => return self.operand(),
        }
        self.separate(node)
    }

    fn separate(&mut self, node: Node) -> Outcome<Option<Node>> {
        let state = self.state(node);
        self.set_state(
            node,
            State {
                detail: state.detail.saturating_add(1),
                ..state
            },
        );
        if self.eat(Symbol::Comma)? {
            return Ok(None);
        }
        self.expect(Symbol::CloseParenthesis)?;
        self.complete_parameters(node)
    }

    fn complete_parameters(&mut self, node: Node) -> Outcome<Option<Node>> {
        let kind = self.tree.kind(node);
        let state = self.state(node);
        let mut index = state.detail;
        while let Some(parameter) = construct::parameter(kind, index)
            .filter(|parameter| parameter.expectation != Expectation::Variadic)
        {
            self.omit(parameter)?;
            index = index.saturating_add(1);
        }
        if kind == Kind::Block {
            self.open_block(node)?;
        }
        let list = construct::list(kind);
        if list == List::Absent {
            return self.close(node).map(Some);
        }
        self.expect(Symbol::OpenBrace)?;
        self.set_state(
            node,
            State {
                phase: Phase::List,
                ..state
            },
        );
        if matches!(list, List::Numbers { .. }) {
            self.leaf(Kind::Data, 0, self.start)?;
        }
        Ok(None)
    }

    fn open_block(&mut self, node: Node) -> Outcome<()> {
        for (index, minimum, maximum) in HEADER_TEXTS {
            let text = self.tree.child(node, index).unwrap_or(node);
            let length = self.tree.characters(text).count();
            if length < minimum || length > maximum {
                return Err(self.tree.problem(text, Problem::ValueOutOfRange));
            }
        }
        self.mask = self.tree.mask(node);
        Ok(())
    }

    fn omit(&mut self, parameter: Parameter) -> Outcome<()> {
        let position = self.start;
        match (parameter.absence, parameter.expectation) {
            (Absence::Forbidden, _) => return Err(self.problem(Problem::TooFewArguments)),
            (Absence::Nothing, _) => (),
            (Absence::Integer(value), Expectation::Number(number)) => {
                self.number(number, value, position)?;
            }
            (Absence::Integer(value), _) => drop(self.leaf(Kind::Integer, value, position)?),
            (Absence::Omitted, _) => drop(self.leaf(Kind::Omitted, 0, position)?),
            (Absence::Text, _) => {
                let text = self.tree.add_range(Kind::Text, position, 0, position)?;
                self.attach(text);
            }
        }
        Ok(())
    }

    pub(crate) fn number(&mut self, number: Number, value: u64, position: usize) -> Outcome<()> {
        let unused = u64::BITS.saturating_sub(number.width);
        let mask = u64::MAX.checked_shr(unused).unwrap_or_default();
        let value = if value == u64::MAX || number.width == 0 {
            mask
        } else {
            value
        };
        if value & !mask != 0 {
            return Err(Diagnostic {
                position,
                problem: Problem::ValueOutOfRange,
            });
        }
        match self.tree.last(self.current).filter(|_| number.shift != 0) {
            None => drop(self.leaf(Kind::Integer, value, position)?),
            Some(packed) => {
                let shifted = value.checked_shl(number.shift).unwrap_or_default();
                let value = self.tree.value(packed) | shifted;
                self.tree.set_value(packed, value);
            }
        }
        Ok(())
    }

    fn types(&mut self) -> Outcome<u64> {
        if !self.eat(Symbol::OpenBrace)? {
            self.type_word()?;
            return Ok(1);
        }
        let mut count = 0_u64;
        while !self.eat(Symbol::CloseBrace)? {
            if count != 0 {
                self.expect(Symbol::Comma)?;
            }
            count = count.saturating_add(1);
            if !self.eat(Symbol::OpenBrace)? {
                self.type_word()?;
                continue;
            }
            self.type_word()?;
            while self.eat(Symbol::Comma)? {
                self.type_word()?;
            }
            self.expect(Symbol::CloseBrace)?;
        }
        Ok(count)
    }

    fn merge_count(&mut self, method: Node, count: u64, position: usize) -> Outcome<()> {
        let Some(flags) = self.tree.last(method) else {
            return Ok(());
        };
        let stated = u64::from(self.tree.argument_count(method));
        let is_omitted = self.tree.source().get(self.tree.position(flags)) == Some(&b',');
        let problem = if !is_omitted && stated != count {
            Problem::WrongArgumentCount
        } else if count > MOST_ARGUMENTS.into() {
            Problem::TooManyArguments
        } else {
            self.tree.set_value(flags, self.tree.value(flags) | count);
            return Ok(());
        };
        Err(Diagnostic { position, problem })
    }

    fn type_word(&mut self) -> Outcome<()> {
        match self.lexeme {
            Lexeme::Word(word) if vocabulary::value(vocabulary::OBJECT_TYPES, word).is_some() => {
                self.advance()
            }
            _ => Err(self.problem(Problem::Expected("an object type"))),
        }
    }

    fn item(&mut self, node: Node) -> Outcome<Option<Node>> {
        let list = construct::list(self.tree.kind(node));
        if matches!(list, List::Blocks | List::Terms | List::Cases) {
            while self.eat(Symbol::Semicolon)? {}
        }
        if list == List::Blocks {
            return if self.lexeme == Lexeme::End {
                Ok(None)
            } else {
                self.operand()
            };
        }
        if self.eat(Symbol::CloseBrace)? {
            return self.close(node).map(Some);
        }
        if list == List::Fields {
            self.field(node)
        } else {
            self.operand()
        }
    }

    pub(crate) fn follow(&mut self) -> Outcome<Option<Node>> {
        if !self.is_next(Symbol::CloseBrace) {
            self.expect(Symbol::Comma)?;
        }
        Ok(None)
    }

    fn collect(&mut self, list: List, node: Node) -> Outcome<Option<Node>> {
        let kind = self.tree.kind(node);
        let is_welcome = match list {
            List::Blocks => kind == Kind::Block,
            List::Cases => matches!(kind, Kind::Case | Kind::Default),
            List::Descriptors => kind == Kind::Data,
            _ => true,
        };
        if !is_welcome {
            return Err(self.tree.problem(node, Problem::MisplacedTerm));
        }
        match list {
            List::Numbers { bytes } => {
                self.store_number(node, bytes.into())?;
                self.follow()
            }
            List::Elements | List::Fields => self.follow(),
            _ => Ok(None),
        }
    }

    fn store_number(&mut self, node: Node, width: usize) -> Outcome<()> {
        let Some(run) = self.tree.previous(node) else {
            return Ok(());
        };
        let is_buffer = self.tree.is(self.current, Operation::Buffer);
        if self.tree.kind(node) == Kind::Text && is_buffer {
            let mut characters = self.tree.characters(node);
            self.tree.remove(node);
            self.tree.trim(run);
            characters.try_for_each(|character| self.tree.extend(run, &[character]))?;
            return self.tree.extend(run, &[0]);
        }
        let value = self.constant(node)?;
        let bytes = value.to_le_bytes();
        let (stored, excess) = bytes.split_at_checked(width).unwrap_or_default();
        if value != u64::MAX && excess.iter().any(|byte| *byte != 0) {
            return Err(self.tree.problem(node, Problem::ValueOutOfRange));
        }
        self.tree.remove(node);
        self.tree.trim(run);
        self.tree.extend(run, stored)
    }

    fn constant(&self, node: Node) -> Outcome<u64> {
        let value = self.tree.integer(node);
        value.ok_or_else(|| self.tree.problem(node, Problem::NotConstant))
    }

    fn settle(&mut self, node: Node) -> Outcome<Option<Node>> {
        let state = self.state(self.current);
        let binds = |operator: &Operator| {
            operator.form != Form::Prefix
                && (state.phase != Phase::Infix
                    || operator.precedence > state.detail
                    || state.detail == ASSIGNMENT
                    || (operator.precedence == ASSIGNMENT && self.is_assignable(node)))
        };
        let operator = match self.lexeme {
            Lexeme::Symbol(symbol) if !self.state(node).is_lowered => {
                construct::operator(symbol).filter(binds)
            }
            _ => None,
        };
        let is_absorbed = operator.is_none() && self.awaits_target(node, state);
        if self.is_constant() && !is_absorbed {
            self.tree.fold(node, self.mask);
        }
        let Some(operator) = operator else {
            return self.deliver(node);
        };
        match operator.form {
            Form::Brackets => {
                self.wrap(node, operator.operation, Phase::Bracket, 0)?;
                self.advance()?;
                return Ok(None);
            }
            Form::Postfix => {
                let wrapper = self.wrap(node, operator.operation, Phase::Infix, TIGHTEST)?;
                self.leave(wrapper);
                self.advance()?;
                return Ok(Some(wrapper));
            }
            Form::Negated => {
                self.wrap(node, Operation::LogicalNot, Phase::Infix, TIGHTEST)?;
            }
            _ => (),
        }
        self.wrap(node, operator.operation, Phase::Infix, operator.precedence)?;
        self.advance()?;
        Ok(None)
    }

    fn is_assignable(&self, node: Node) -> bool {
        match self.tree.kind(node) {
            Kind::Operation(operation) => operation.fits(Argument::Target),
            kind => matches!(
                kind,
                Kind::Name | Kind::Local | Kind::Argument | Kind::Debug | Kind::Call
            ),
        }
    }

    fn awaits_target(&self, node: Node, receiver: State) -> bool {
        let last = self.tree.last(node).map(|last| self.tree.kind(last));
        receiver.phase == Phase::Infix
            && self.tree.is(self.current, Operation::Store)
            && self.state(node).is_symbolic
            && last == Some(Kind::Omitted)
    }

    fn deliver(&mut self, node: Node) -> Outcome<Option<Node>> {
        let receiver = self.current;
        let state = self.state(receiver);
        match state.phase {
            Phase::Parameters => {
                let parameter = construct::parameter(self.tree.kind(receiver), state.detail);
                if let Some(Parameter {
                    expectation: Expectation::Number(number),
                    ..
                }) = parameter
                {
                    let value = self.constant(node)?;
                    let position = self.tree.position(node);
                    self.tree.discard(node);
                    self.number(number, value, position)?;
                }
                self.separate(receiver)
            }
            Phase::List => self.collect(construct::list(self.tree.kind(receiver)), node),
            Phase::Infix => self.complete_operator(receiver, state).map(Some),
            Phase::Group => {
                self.expect(Symbol::CloseParenthesis)?;
                self.leave(receiver);
                self.tree.replace(receiver, node);
                let state = self.state(node);
                self.set_state(
                    node,
                    State {
                        is_symbolic: false,
                        ..state
                    },
                );
                Ok(Some(node))
            }
            Phase::Bracket => {
                self.leaf(Kind::Omitted, 0, self.start)?;
                self.expect(Symbol::CloseBracket)?;
                self.leave(receiver);
                self.mark_symbolic(receiver);
                Ok(Some(receiver))
            }
            Phase::Arguments => {
                if self.eat(Symbol::Comma)? {
                    return Ok(None);
                }
                self.expect(Symbol::CloseParenthesis)?;
                self.leave(receiver);
                Ok(Some(receiver))
            }
            _ => {
                if self.is_alternative_next() {
                    return self.operand();
                }
                self.leave(receiver);
                Ok(Some(receiver))
            }
        }
    }

    fn is_alternative_next(&self) -> bool {
        let Lexeme::Word(word) = self.lexeme else {
            return false;
        };
        matches!(
            construct::find(word),
            Some(Construct::ElseIf | Construct::Term(Kind::Operation(Operation::Else)))
        )
    }

    fn mark_symbolic(&mut self, node: Node) {
        self.set_state(
            node,
            State {
                is_symbolic: true,
                ..State::default()
            },
        );
    }

    fn complete_operator(&mut self, node: Node, state: State) -> Outcome<Node> {
        self.leave(node);
        let Kind::Operation(operation) = self.tree.kind(node) else {
            return Ok(node);
        };
        if operation == Operation::Store {
            return Ok(self.assign(node));
        }
        let arguments = operation.signature().arguments();
        let targets = arguments.filter(|argument| *argument == Argument::Target);
        for remaining in (0..targets.count()).rev() {
            let target = match self.tree.first(node) {
                Some(first) if remaining == 0 && state.detail == ASSIGNMENT => {
                    self.tree.duplicate(first)?
                }
                _ => {
                    let position = self.tree.position(node);
                    self.tree.add(Kind::Omitted, position)?
                }
            };
            self.tree.append(node, target);
        }
        self.mark_symbolic(node);
        Ok(node)
    }

    fn assign(&mut self, node: Node) -> Node {
        let (Some(destination), Some(value)) = (self.tree.first(node), self.tree.last(node)) else {
            return node;
        };
        let target = self
            .tree
            .last(value)
            .filter(|target| self.tree.kind(*target) == Kind::Omitted)
            .filter(|_| self.state(value).is_symbolic);
        self.tree.remove(destination);
        let Some(target) = target else {
            self.tree.append(node, destination);
            return node;
        };
        self.tree.replace(target, destination);
        self.tree.replace(node, value);
        value
    }

    fn close(&mut self, node: Node) -> Outcome<Node> {
        let state = self.state(node);
        let kind = self.tree.kind(node);
        self.leave(node);
        match kind {
            Kind::Operation(Operation::Buffer) | Kind::RawData => Ok(self.close_buffer(node)),
            Kind::Operation(Operation::Package) => Ok(self.close_package(node)),
            Kind::Operation(Operation::Method | Operation::While)
            | Kind::Block
            | Kind::Function
            | Kind::Switch
            | Kind::For => self.close_scope(node, kind, state),
            Kind::Print | Kind::PrintTo => self.close_print(node, kind),
            Kind::Template | Kind::Macro(_) | Kind::Connection => self.close_resource(node, kind),
            _ => Ok(node),
        }
    }

    fn close_buffer(&mut self, node: Node) -> Node {
        self.tree.set_kind(node, Kind::Operation(Operation::Buffer));
        let count = self.tree.first(node);
        let length = self.tree.last(node).map(|run| self.tree.bytes(run).len());
        if let Some((count, length)) = count.zip(length) {
            self.count(count, length);
        }
        node
    }

    fn close_package(&mut self, node: Node) -> Node {
        let elements = self.tree.children(node).skip(1).count();
        if let Some(count) = self.tree.first(node) {
            self.count(count, elements);
        }
        self.tree.choose_package(node);
        node
    }

    fn count(&mut self, count: Node, length: usize) {
        if self.tree.kind(count) == Kind::Omitted {
            self.tree.turn_into(count, Kind::Integer, wide(length));
        }
    }
}

const fn is_rewritten(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Switch | Kind::For | Kind::Print | Kind::PrintTo | Kind::Function
    )
}

fn is_bare(kind: Kind) -> bool {
    construct::parameter(kind, 0).is_none_or(|first| first.absence != Absence::Forbidden)
}
