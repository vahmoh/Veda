// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Syntax trees become source text: one loop visits the nodes and punctuates between them.

use core::fmt::{self, Display, Formatter, Write};
use core::iter::successors;

use crate::bytecode::operation::{Argument, Operation};
use crate::foundation::identifier::CompressedIdentifier;
use crate::foundation::layout::wide;
use crate::foundation::name::{Origin, Segment};
use crate::language::grammar::construct::{self, ESCAPE, Form, List, list, numbers, parameter};
use crate::language::grammar::style::{Expression, Style};
use crate::language::lexicon::literal::Characters;
use crate::language::lexicon::vocabulary::{OBJECT_TYPES, Vocabulary, word};
use crate::language::syntax::tree::{Finished, Kind, Node, Visit};

pub(crate) const LINE: usize = 1;
pub(crate) const ROW: usize = usize::MAX;
pub(crate) const SHORTEST_TEXT: usize = 4;

pub(crate) type Written<Value> = Result<Value, fmt::Error>;

const PACKAGE_COLUMNS: usize = 8;
const BUFFER_COLUMNS: usize = 16;
const DEEPEST_INDENTATION: usize = 32;
const SUBJECT_DISTANCE: usize = 4;
const HARDWARE_IDENTIFIER: [u8; 4] = *b"_HID";
const COMPATIBLE_IDENTIFIER: [u8; 4] = *b"_CID";

pub(crate) struct Printer<'source, 'memory, 'output, 'settings> {
    pub(crate) tree: Finished<'source, 'memory>,
    pub(crate) is_symbolic: bool,
    pub(crate) offset: u64,
    output: &'output mut Formatter<'settings>,
    depth: usize,
    columns: usize,
    index: usize,
}

pub(crate) fn print(
    tree: Finished<'_, '_>,
    block: Node,
    output: &mut Formatter<'_>,
) -> fmt::Result {
    let mut printer = Printer {
        tree,
        is_symbolic: !output.alternate(),
        offset: 0,
        output,
        depth: 0,
        columns: LINE,
        index: 0,
    };
    printer.run(block)?;
    printer.write_char('\n')
}

pub(crate) struct Digits(pub(crate) u64);

impl Display for Digits {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let Self(value) = *self;
        let width = match value {
            0..=9 => return write!(formatter, "{value}"),
            u64::MAX => return formatter.write_str("Ones"),
            10..=0xFF => 2,
            0x100..=0xFFFF => 4,
            0x1_0000..=0xFFFF_FFFF => 8,
            _ => 16,
        };
        write!(formatter, "0x{value:0width$X}")
    }
}

impl Write for Printer<'_, '_, '_, '_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.output.write_str(text)
    }
}

pub(crate) fn textual(bytes: &[u8]) -> Option<Characters<'_>> {
    let (end, text) = bytes.split_last()?;
    let is_printable = text.iter().all(|byte| matches!(byte, b' '..=b'~'));
    let is_text = *end == 0 && text.len() >= SHORTEST_TEXT && is_printable;
    is_text.then(|| Characters::plain(text))
}

impl Printer<'_, '_, '_, '_> {
    fn run(&mut self, root: Node) -> fmt::Result {
        let mut visit = Visit::Enter(root);
        loop {
            visit = match visit {
                Visit::Enter(node) => {
                    if self.is_grouped(node) {
                        self.write_char('(')?;
                    }
                    if self.constant(node)? {
                        Visit::Leave(node)
                    } else {
                        self.advance(node, None)?
                    }
                }
                Visit::Leave(node) => {
                    if self.is_grouped(node) {
                        self.write_char(')')?;
                    }
                    let parent = self.tree.parent(node).filter(|_| node != root);
                    let Some(parent) = parent else {
                        return Ok(());
                    };
                    self.advance(parent, Some(node))?
                }
            };
        }
    }

    fn advance(&mut self, parent: Node, previous: Option<Node>) -> Written<Visit> {
        let style = self.style(parent);
        let next = self.following(parent, style, previous);
        match style {
            Style::Word(word) => self.punctuate_word(parent, word, previous, next)?,
            Style::Call => self.punctuate_call(parent, previous, next)?,
            Style::Operator(expression) => self.punctuate_operator(expression, previous, next)?,
            Style::Alternative if previous.is_some() && next.is_some() => self.write_char(' ')?,
            Style::Declarations if previous.is_some() && next.is_some() => self.line()?,
            Style::Negation | Style::Alternative | Style::Declarations => (),
        }
        Ok(next.map_or(Visit::Leave(parent), Visit::Enter))
    }

    fn following(&self, parent: Node, style: Style, previous: Option<Node>) -> Option<Node> {
        let tree = &self.tree;
        let first = tree.first(parent);
        let next = previous.map_or(first, |previous| tree.next(previous));
        match style {
            Style::Word(_) | Style::Call => {
                successors(next, |next| tree.next(*next)).find(|next| !self.is_trimmed(*next))
            }
            Style::Operator(Expression { target, .. }) => match (previous, target) {
                (None, _) => target.or(first),
                (Some(previous), Some(target)) if previous == target => first,
                _ => next.filter(|next| {
                    Some(*next) != target && tree.place(*next) != Some(Argument::Target)
                }),
            },
            Style::Declarations if previous.is_none() => next.and_then(|next| tree.next(next)),
            Style::Declarations | Style::Negation | Style::Alternative => next,
        }
    }

    fn is_item(&self, node: Node) -> bool {
        self.tree.place(node).is_some_and(Argument::is_list)
    }

    fn is_trimmed(&self, node: Node) -> bool {
        let mut parameters = successors(Some(node), |node| self.tree.next(*node))
            .take_while(|node| !self.is_item(*node))
            .peekable();
        parameters.peek().is_some() && parameters.all(|node| self.is_implied(node))
    }

    fn is_implied(&self, node: Node) -> bool {
        let value = match self.tree.kind(node) {
            Kind::Omitted => return true,
            Kind::Integer => self.tree.value(node),
            _ => return false,
        };
        let parent = self.tree.parent(node).unwrap_or(node);
        let count = match self.tree.kind(parent) {
            Kind::Operation(Operation::External) if self.tree.needs_count(parent) => return false,
            Kind::Operation(Operation::Method | Operation::External) => 0,
            Kind::Operation(Operation::Buffer) => self.content_length(parent),
            Kind::Operation(Operation::Package | Operation::VariablePackage) => {
                self.tree.children(parent).skip(1).count()
            }
            _ => return false,
        };
        wide(count) == value
    }

    pub(crate) fn content_length(&self, buffer: Node) -> usize {
        let runs = self.tree.children(buffer).skip(1);
        runs.map(|run| self.tree.bytes(run).len())
            .fold(0, usize::saturating_add)
    }

    fn punctuate_word(
        &mut self,
        node: Node,
        word: &str,
        previous: Option<Node>,
        next: Option<Node>,
    ) -> fmt::Result {
        let next_parameter = next.filter(|next| !self.is_item(*next));
        match previous {
            Some(item) if self.is_item(item) => return self.separate(node, previous, next),
            Some(_) if next_parameter.is_some() => return self.write_str(", "),
            Some(_) => self.write_char(')')?,
            None => {
                self.write_str(word)?;
                if next_parameter.is_some() {
                    return self.write_str(" (");
                }
                if parameter(self.tree.kind(node), 0).is_some() {
                    self.write_str(" ()")?;
                }
            }
        }
        if list(self.tree.kind(node)) == List::Absent {
            return Ok(());
        }
        let columns = self.choose_columns(node);
        self.write_char(' ')?;
        self.open('{', columns)?;
        self.offset = 0;
        self.separate(node, None, next)
    }

    fn separate(&mut self, node: Node, previous: Option<Node>, next: Option<Node>) -> fmt::Result {
        let Some(next) = next else {
            return self.close('}');
        };
        match list(self.tree.kind(node)) {
            List::Elements | List::Fields => return self.item(),
            List::Numbers { .. } => return Ok(()),
            _ => (),
        }
        let Some(previous) = previous else {
            return self.line();
        };
        let tree = &self.tree;
        if tree.is(previous, Operation::If) && tree.is(next, Operation::Else) {
            return self.write_char(' ');
        }
        let is_wide = tree.is_scope(previous)
            || tree.is_scope(next)
            || self.holds_declarations(previous)
            || list(tree.kind(previous)) == List::Fields;
        if is_wide {
            self.write_char('\n')?;
        }
        self.line()
    }

    fn choose_columns(&self, node: Node) -> usize {
        let items = self.tree.children(node).filter(|item| self.is_item(*item));
        match list(self.tree.kind(node)) {
            List::Elements => {
                let (count, is_plain) = items.fold((0_usize, true), |(count, is_plain), item| {
                    let is_plain = is_plain && self.tree.is_leaf(item);
                    (count.saturating_add(1), is_plain)
                });
                match (is_plain, count > PACKAGE_COLUMNS) {
                    (false, _) => LINE,
                    (true, true) => PACKAGE_COLUMNS,
                    (true, false) => ROW,
                }
            }
            List::Numbers { .. } => buffer_columns(self.content_length(node)),
            _ => LINE,
        }
    }

    fn punctuate_call(
        &mut self,
        node: Node,
        previous: Option<Node>,
        next: Option<Node>,
    ) -> fmt::Result {
        let is_name = previous == self.tree.first(node);
        match (previous, next) {
            (None, _) => Ok(()),
            (_, Some(_)) => self.write_str(if is_name { " (" } else { ", " }),
            (_, None) => self.write_str(if is_name { " ()" } else { ")" }),
        }
    }

    fn punctuate_operator(
        &mut self,
        expression: Expression,
        previous: Option<Node>,
        next: Option<Node>,
    ) -> fmt::Result {
        let Expression {
            symbol,
            form,
            target,
            ..
        } = expression;
        match (form, previous, next) {
            (Form::Brackets, Some(_), None) => self.write_char(']'),
            (Form::Postfix, Some(_), None) => self.write_str(symbol),
            (Form::Prefix, None, Some(_)) if next != target => self.write_str(symbol),
            (_, None, _) | (_, _, None) => Ok(()),
            (Form::Prefix, ..) => write!(self, " = {symbol}"),
            _ if previous == target => self.write_str(" = "),
            (Form::Brackets, ..) => self.write_char('['),
            _ => write!(self, " {symbol} "),
        }
    }

    fn constant(&mut self, node: Node) -> Written<bool> {
        let tree = self.tree;
        let value = tree.value(node);
        match tree.kind(node) {
            Kind::Omitted => (),
            Kind::Integer => self.integer(node, value)?,
            Kind::Text => write!(self, "{}", tree.characters(node))?,
            Kind::Name | Kind::Segment => self.name(node)?,
            Kind::Local => write!(self, "Local{value}")?,
            Kind::Argument => write!(self, "Arg{value}")?,
            Kind::Revision => self.write_str("Revision")?,
            Kind::Debug => self.write_str("Debug")?,
            Kind::Bytes | Kind::Data => self.content(tree.bytes(node))?,
            Kind::Unit | Kind::Gap | Kind::Access | Kind::Connection => self.entry(node)?,
            Kind::Operation(Operation::Buffer) => return self.notation(node),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn integer(&mut self, node: Node, value: u64) -> fmt::Result {
        let is_encoded = matches!(
            self.tree.place(node),
            None | Some(Argument::Byte | Argument::Word | Argument::DoubleWord)
        );
        if let Some(parent) = self.tree.parent(node).filter(|_| is_encoded) {
            return self.encoded(node, parent, value);
        }
        let is_identifier = matches!(
            self.subject(node),
            Some(HARDWARE_IDENTIFIER | COMPATIBLE_IDENTIFIER)
        );
        match compressed(value).filter(|_| is_identifier) {
            Some(identifier) => write!(self, "EisaId (\"{identifier}\")"),
            None => write!(self, "{}", Digits(value)),
        }
    }

    fn encoded(&mut self, node: Node, parent: Node, value: u64) -> fmt::Result {
        let kind = self.tree.kind(parent);
        let preceding = successors(self.tree.previous(node), |node| self.tree.previous(*node));
        let mut is_first = true;
        for number in numbers(kind, preceding.count()) {
            let rest = value.wrapping_shr(number.shift);
            if !is_first {
                if rest == 0 && kind == Kind::Operation(Operation::Method) {
                    return Ok(());
                }
                self.write_str(", ")?;
            }
            is_first = false;
            let unused = u64::BITS.saturating_sub(number.width);
            self.number(number.vocabulary, rest & u64::MAX.wrapping_shr(unused))?;
        }
        if !is_first {
            return Ok(());
        }
        if kind != Kind::Operation(Operation::External) {
            return write!(self, "{}", Digits(value));
        }
        self.write_str(", ")?;
        self.open('{', ROW)?;
        for _ in 0..value {
            self.item()?;
            self.number(OBJECT_TYPES, 0)?;
        }
        self.close('}')
    }

    pub(crate) fn number(&mut self, vocabulary: Vocabulary, value: u64) -> fmt::Result {
        match word(vocabulary, value) {
            Some(word) => self.write_str(word),
            None => write!(self, "{}", Digits(value)),
        }
    }

    pub(crate) fn subject(&self, node: Node) -> Option<[u8; 4]> {
        let tree = &self.tree;
        let ancestors = successors(tree.parent(node), |node| tree.parent(*node));
        let declaration = ancestors.take(SUBJECT_DISTANCE).find(|ancestor| {
            tree.is(*ancestor, Operation::Name) || tree.is(*ancestor, Operation::Method)
        });
        let name = tree.path(tree.first(declaration?)?);
        name.segments().last().map(Segment::bytes)
    }

    pub(crate) fn name(&mut self, node: Node) -> fmt::Result {
        let tree = self.tree;
        let path = tree.path(node);
        let is_called = tree
            .parent(node)
            .is_some_and(|parent| tree.kind(parent) == Kind::Call);
        let is_expected = tree.place(node) == Some(Argument::Name) && !is_called;
        let Some(segment) = path.segments().next() else {
            let is_clear = match path.origin() {
                Origin::Root => true,
                Origin::Scope { ascent } => is_expected && ascent != 0,
            };
            return write!(self, "{}{path}", if is_clear { "" } else { "." });
        };
        if !path.is_simple() {
            return write!(self, "{path}");
        }
        let is_reserved = if is_expected {
            construct::is_value
        } else {
            |word: &str| construct::find(word).is_some()
        };
        self.segment(segment, is_reserved)
    }

    pub(crate) fn segment(
        &mut self,
        segment: Segment,
        is_reserved: fn(&str) -> bool,
    ) -> fmt::Result {
        let bytes = segment.bytes();
        let full = str::from_utf8(&bytes).unwrap_or_default();
        let short = full.trim_end_matches('_');
        if !is_reserved(short) {
            return write!(self, "{segment}");
        }
        if short == full {
            self.write_char(ESCAPE)?;
        }
        self.write_str(full)
    }

    pub(crate) fn content(&mut self, bytes: &[u8]) -> fmt::Result {
        match textual(bytes) {
            Some(text) => write!(self, "{text}"),
            None => self.bytes(bytes),
        }
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) -> fmt::Result {
        for byte in bytes {
            self.item()?;
            write!(self, "0x{byte:02X}")?;
        }
        Ok(())
    }

    pub(crate) fn open(&mut self, brace: char, columns: usize) -> fmt::Result {
        self.columns = columns;
        self.index = 0;
        if columns != ROW {
            self.depth = self.depth.saturating_add(1);
        }
        self.write_char(brace)
    }

    pub(crate) fn close(&mut self, brace: char) -> fmt::Result {
        if self.columns != ROW {
            self.depth = self.depth.saturating_sub(1);
            if self.index != 0 {
                self.line()?;
            }
        }
        self.columns = LINE;
        self.index = 1;
        self.write_char(brace)
    }

    pub(crate) fn item(&mut self) -> fmt::Result {
        if self.index != 0 {
            self.write_char(',')?;
        }
        let is_broken = self.columns != ROW && self.index.is_multiple_of(self.columns);
        if is_broken {
            return self.line();
        }
        if self.index != 0 {
            self.write_char(' ')?;
        }
        self.index = self.index.saturating_add(1);
        Ok(())
    }

    pub(crate) fn line(&mut self) -> fmt::Result {
        self.index = self.index.saturating_add(1);
        self.write_char('\n')?;
        for _ in 0..self.depth.min(DEEPEST_INDENTATION) {
            self.write_str("    ")?;
        }
        Ok(())
    }
}

pub(crate) const fn buffer_columns(length: usize) -> usize {
    if length > BUFFER_COLUMNS {
        BUFFER_COLUMNS
    } else {
        ROW
    }
}

fn compressed(value: u64) -> Option<CompressedIdentifier> {
    let identifier = CompressedIdentifier::from_value(value.try_into().ok()?);
    let characters = identifier.characters();
    let spelling = str::from_utf8(&characters).ok()?;
    let parsed = CompressedIdentifier::parse(spelling).ok()?;
    (parsed == identifier).then_some(identifier)
}
