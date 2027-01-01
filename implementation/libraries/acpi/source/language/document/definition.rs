// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Data tables written as text: numbers, texts, identifiers and labels, a field in every line.

use core::fmt::{self, Display, Formatter, Write};

use crate::bytecode::arithmetic::evaluate;
use crate::bytecode::operation::Operation;
use crate::foundation::checksum::{complement, sum};
use crate::foundation::error::{Error, Result};
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::layout::{narrow, size};
use crate::foundation::numeral;
use crate::foundation::slice::length_through;
use crate::foundation::writer::Writer;
use crate::language::document::diagnostic::{Diagnostic, Outcome, Problem};
use crate::language::grammar::construct::{Form, Operator, operator};
use crate::language::lexicon::lexeme::Symbol;
use crate::table::system::header::HEADER_LENGTH;

const LENGTH_POSITION: usize = 4;
const CHECKSUM_POSITION: usize = 9;
const DEEPEST: usize = 64;
const ROW: usize = 16;
const NAME_WIDTH: usize = 24;
const HEADER_FIELDS: usize = 9;
const UNSEALED_FIELDS: usize = 2;
const SIGNATURE: &str = "Signature";
const RAW_DATA: &str = "Raw Table Data";
const UNSEALED: &str = "FACS";

type Label = [[u8; 4]; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Number { width: usize },
    Characters { width: usize },
    Text,
    WideText,
    Identifier,
    Bytes,
    Label,
}

const FIELDS: [(&str, Shape); 23] = [
    (SIGNATURE, Shape::Characters { width: 4 }),
    ("Table Length", Shape::Number { width: 4 }),
    ("Revision", Shape::Number { width: 1 }),
    ("Checksum", Shape::Number { width: 1 }),
    ("Oem ID", Shape::Characters { width: 6 }),
    ("Oem Table ID", Shape::Characters { width: 8 }),
    ("Oem Revision", Shape::Number { width: 4 }),
    ("Asl Compiler ID", Shape::Characters { width: 4 }),
    ("Asl Compiler Revision", Shape::Number { width: 4 }),
    ("UINT8", Shape::Number { width: 1 }),
    ("UINT16", Shape::Number { width: 2 }),
    ("UINT24", Shape::Number { width: 3 }),
    ("UINT32", Shape::Number { width: 4 }),
    ("UINT40", Shape::Number { width: 5 }),
    ("UINT48", Shape::Number { width: 6 }),
    ("UINT56", Shape::Number { width: 7 }),
    ("UINT64", Shape::Number { width: 8 }),
    ("String", Shape::Text),
    ("DevicePath", Shape::Text),
    ("Unicode", Shape::WideText),
    ("GUID", Shape::Identifier),
    ("Buffer", Shape::Bytes),
    ("Label", Shape::Label),
];

const fn is_blank(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\r' | '\x0B' | '\x0C')
}

const fn is_word(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

fn is_same(left: &str, right: &str) -> bool {
    let [left, right] = [left, right].map(|name| {
        let letters = name.bytes().filter(|byte| !byte.is_ascii_whitespace());
        letters.map(|byte| byte.to_ascii_lowercase())
    });
    left.eq(right)
}

fn shape(name: &str) -> Option<Shape> {
    let entry = FIELDS.iter().find(|(field, _)| is_same(field, name));
    entry.map(|(_, shape)| *shape)
}

#[derive(Clone, Copy, Debug)]
struct Names<'source, 'memory> {
    source: &'source str,
    labels: &'memory [Label],
}

fn name_of(source: &str, [start, length, _]: Label) -> &str {
    let [start, length] = [start, length].map(|number| size(u32::from_le_bytes(number)));
    let end = start.saturating_add(length);
    source.get(start..end).unwrap_or_default()
}

fn exchange(labels: &mut [Label], left: usize, right: usize) {
    if let Ok([left, right]) = labels.get_disjoint_mut([left, right]) {
        core::mem::swap(left, right);
    }
}

fn sift(source: &str, labels: &mut [Label], start: usize) {
    let mut parent = start;
    loop {
        let name = |index: usize| labels.get(index).map(|label| name_of(source, *label));
        let left = parent.saturating_mul(2).saturating_add(1);
        let right = left.saturating_add(1);
        let child = if name(right) > name(left) {
            right
        } else {
            left
        };
        if name(child) <= name(parent) {
            return;
        }
        exchange(labels, parent, child);
        parent = child;
    }
}

fn sort(source: &str, labels: &mut [Label]) {
    for parent in (0..labels.len()).rev() {
        sift(source, labels, parent);
    }
    for end in (1..labels.len()).rev() {
        exchange(labels, 0, end);
        sift(source, labels.get_mut(..end).unwrap_or_default(), 0);
    }
}

impl Names<'_, '_> {
    fn find(&self, name: &str) -> Option<u64> {
        let position = self
            .labels
            .binary_search_by(|label| name_of(self.source, *label).cmp(name));
        let [_, _, offset] = *self.labels.get(position.ok()?)?;
        Some(u32::from_le_bytes(offset).into())
    }
}

#[derive(Clone, Copy, Debug)]
struct Scanner<'source> {
    source: &'source str,
    position: usize,
}

impl<'source> Scanner<'source> {
    fn rest(&self) -> &'source str {
        self.source.get(self.position..).unwrap_or_default()
    }

    fn advance(&mut self, length: usize) -> &'source str {
        let taken = self.rest().get(..length).unwrap_or_default();
        self.position = self.position.saturating_add(taken.len());
        taken
    }

    fn take_while(&mut self, belongs: impl Fn(char) -> bool) -> &'source str {
        let rest = self.rest();
        let end = rest.find(|character| !belongs(character));
        self.advance(end.unwrap_or(rest.len()))
    }

    const fn problem(&self, problem: Problem) -> Diagnostic {
        Diagnostic {
            position: self.position,
            problem,
        }
    }

    fn skip(&mut self, crosses_lines: bool) -> Outcome<()> {
        loop {
            self.take_while(|character| {
                is_blank(character) || (crosses_lines && character == '\n')
            });
            let rest = self.rest();
            let end = if rest.starts_with("//") {
                self.take_while(|character| character != '\n');
                continue;
            } else if let Some(comment) = rest.strip_prefix("/*") {
                let length = length_through(comment.as_bytes(), b"*/");
                length.map(|length| length.saturating_add(2))
            } else if rest.starts_with('[') {
                let end = rest.find([']', '\n']);
                let end = end.map(|end| end.saturating_add(1));
                end.filter(|end| {
                    rest.get(..*end)
                        .is_some_and(|comment| comment.ends_with(']'))
                })
            } else if let Some(line) = rest.strip_prefix('\\')
                && let Some(following) = line.trim_start_matches(is_blank).strip_prefix('\n')
            {
                Some(rest.len().saturating_sub(following.len()))
            } else {
                return Ok(());
            };
            self.advance(end.ok_or_else(|| self.problem(Problem::UnterminatedComment))?);
        }
    }

    fn next(&self) -> Option<char> {
        let character = self.rest().chars().next();
        character.filter(|character| *character != '\n')
    }

    fn field(&mut self) -> Outcome<Option<&'source str>> {
        self.skip(true)?;
        if self.rest().is_empty() {
            return Ok(None);
        }
        let name = self
            .take_while(|character| !matches!(character, ':' | '\n'))
            .trim_end();
        if is_same(name, RAW_DATA) {
            return Ok(None);
        }
        if self.advance(1) == ":" {
            Ok(Some(name))
        } else {
            Err(self.problem(Problem::Expected(":")))
        }
    }

    fn finish(&mut self) -> Outcome<()> {
        self.skip(false)?;
        if self.next().is_none() {
            Ok(())
        } else {
            Err(self.problem(Problem::Expected("the end of the line")))
        }
    }

    fn ignore(&mut self) -> Outcome<()> {
        while let Some(character) = self.next() {
            self.advance(character.len_utf8());
            self.skip(false)?;
        }
        Ok(())
    }

    fn text(&mut self) -> Outcome<&'source str> {
        if self.rest().starts_with('"') {
            let unterminated = self.problem(Problem::UnterminatedText);
            self.advance(1);
            let text = self.take_while(|character| !matches!(character, '"' | '\n'));
            return if self.advance(1) == "\"" {
                Ok(text)
            } else {
                Err(unterminated)
            };
        }
        let rest = self.rest();
        let end = rest.char_indices().find(|(index, character)| {
            let following = rest.get(*index..).unwrap_or_default();
            matches!(character, '\n' | '[')
                || following.starts_with("//")
                || following.starts_with("/*")
        });
        let length = end.map_or(rest.len(), |(index, _)| index);
        Ok(self.advance(length).trim_end())
    }

    fn symbol(&self) -> Option<Symbol> {
        Symbol::find(self.rest())
    }

    fn accept(&mut self, symbol: Symbol) {
        self.advance(symbol.spelling().len());
    }

    fn number(&mut self) -> Outcome<u64> {
        let invalid = self.problem(Problem::InvalidNumber);
        let (digits, _) = numeral::split_radix(self.take_while(is_word).as_bytes());
        numeral::whole(digits, 16).ok_or(invalid)
    }

    fn operand(&mut self, names: &Names<'_, '_>) -> Outcome<u64> {
        if !self.rest().starts_with('$') {
            return self.number();
        }
        let undefined = self.problem(Problem::UndefinedName);
        self.advance(1);
        names.find(self.take_while(is_word)).ok_or(undefined)
    }

    fn expression(&mut self, names: &Names<'_, '_>) -> Outcome<u64> {
        let mut waiting = [(None::<Operator>, 0_u64); DEEPEST];
        let mut depth = 0_usize;
        loop {
            self.skip(false)?;
            let opening = match self.symbol() {
                Some(Symbol::OpenParenthesis) => Some(None),
                Some(symbol) => operator(symbol)
                    .filter(|operator| operator.form == Form::Prefix)
                    .map(Some),
                None => None,
            };
            if let (Some(operator), Some(symbol)) = (opening, self.symbol()) {
                let nested = self.problem(Problem::NestedTooDeeply);
                *waiting.get_mut(depth).ok_or(nested)? = (operator, 0);
                depth = depth.saturating_add(1);
                self.accept(symbol);
                continue;
            }
            let mut value = self.operand(names)?;
            let operator = loop {
                self.skip(false)?;
                let next = self.symbol().and_then(operator);
                let next = next.filter(|next| matches!(next.form, Form::Binary | Form::Negated));
                let precedence = next.map_or(0, |next| next.precedence);
                while let Some(top) = depth.checked_sub(1)
                    && let Some((Some(operator), left)) = waiting.get(top).copied()
                    && operator.precedence >= precedence
                {
                    let computed = compute(operator, left, value);
                    value =
                        computed.map_err(|error| Diagnostic::caused_by(error, self.position))?;
                    depth = top;
                }
                if self.symbol() != Some(Symbol::CloseParenthesis) {
                    break next;
                }
                let closing = self.problem(Problem::UnexpectedCharacter);
                depth = depth.checked_sub(1).ok_or(closing)?;
                self.accept(Symbol::CloseParenthesis);
            };
            if operator.is_none() {
                return if depth == 0 {
                    Ok(value)
                } else {
                    Err(self.problem(Problem::Expected(")")))
                };
            }
            let nested = self.problem(Problem::NestedTooDeeply);
            *waiting.get_mut(depth).ok_or(nested)? = (operator, value);
            depth = depth.saturating_add(1);
            if let Some(symbol) = self.symbol() {
                self.accept(symbol);
            }
        }
    }

    fn bytes(&mut self, writer: &mut Writer<'_>) -> Outcome<()> {
        while self.next().is_some() {
            let too_wide = self.problem(Problem::ValueOutOfRange);
            let byte = u8::try_from(self.number()?).map_err(|_| too_wide)?;
            let written = writer.write(&byte);
            written.map_err(|error| Diagnostic::caused_by(error, self.position))?;
            self.skip(false)?;
            if self.symbol() == Some(Symbol::Comma) {
                self.accept(Symbol::Comma);
                self.skip(false)?;
            }
        }
        Ok(())
    }

    fn value(
        &mut self,
        shape: Shape,
        names: &Names<'_, '_>,
        writer: &mut Writer<'_>,
    ) -> Outcome<()> {
        self.skip(false)?;
        let position = self.position;
        let written = match shape {
            Shape::Number { width } => {
                let bytes = self.expression(names)?.to_le_bytes();
                let (value, excess) = bytes.split_at_checked(width).unwrap_or_default();
                if excess.iter().any(|byte| *byte != 0) {
                    return Err(Diagnostic {
                        position,
                        problem: Problem::ValueOutOfRange,
                    });
                }
                writer.append(value)
            }
            Shape::Characters { width } => {
                let text = self.text()?;
                let padding = width.checked_sub(text.len());
                let padding = padding.ok_or(Error::ValueOutOfRange);
                padding.and_then(|padding| {
                    writer.append(text.as_bytes())?;
                    writer.fill(0, padding)
                })
            }
            Shape::Text => {
                let text = self.text()?;
                writer
                    .append(text.as_bytes())
                    .and_then(|()| writer.write(&0_u8))
            }
            Shape::WideText => {
                let mut units = self.text()?.encode_utf16().chain([0]);
                units.try_for_each(|unit| writer.write(&unit))
            }
            Shape::Identifier => UniversallyUniqueIdentifier::parse(self.text()?)
                .and_then(|identifier| writer.write(&identifier)),
            Shape::Bytes => return self.bytes(writer),
            Shape::Label => {
                self.take_while(is_word);
                Ok(())
            }
        };
        written.map_err(|error| Diagnostic::caused_by(error, position))
    }
}

fn compute(operator: Operator, left: u64, right: u64) -> Result<u64> {
    let operands = match operator.form {
        Form::Prefix => [right, 0],
        _ => [left, right],
    };
    let result = evaluate(operator.operation, operands).ok_or(Error::Unsupported)??;
    let is_logical = matches!(
        operator.operation,
        Operation::LogicalAnd
            | Operation::LogicalOr
            | Operation::LogicalNot
            | Operation::LogicalEqual
            | Operation::LogicalGreater
            | Operation::LogicalLess
    );
    let is_true = (result != 0) != (operator.form == Form::Negated);
    Ok(if is_logical { is_true.into() } else { result })
}

#[derive(Clone, Copy, Debug)]
pub struct Definition<'source, 'memory> {
    names: Names<'source, 'memory>,
    length: usize,
}

impl<'source, 'memory> Definition<'source, 'memory> {
    pub fn parse(source: &'source str, memory: &'memory mut [u8]) -> Result<Self, Diagnostic> {
        let labels: &'memory mut [Label] = memory.as_chunks_mut().0.as_chunks_mut().0;
        let mut scanner = Scanner {
            source,
            position: 0,
        };
        let mut writer = Writer::measuring();
        let mut count = 0_usize;
        let unknown = Names {
            source,
            labels: &[],
        };
        while let Some(name) = scanner.field()? {
            let expected = Problem::Expected("the type or the name of a field");
            let shape = shape(name).ok_or_else(|| scanner.problem(expected))?;
            scanner.skip(false)?;
            let position = scanner.position;
            match shape {
                Shape::Number { width } => {
                    scanner.ignore()?;
                    let filled = writer.fill(0, width);
                    filled.map_err(|error| Diagnostic::caused_by(error, position))?;
                }
                Shape::Label => {
                    let label = scanner.take_while(is_word);
                    if label.is_empty() {
                        return Err(Diagnostic {
                            position,
                            problem: Problem::InvalidName,
                        });
                    }
                    let full = scanner.problem(Problem::OutOfMemory);
                    let entry = [position, label.len(), writer.position()];
                    *labels.get_mut(count).ok_or(full)? =
                        entry.map(|number| narrow(number).to_le_bytes());
                    count = count.saturating_add(1);
                }
                _ => scanner.value(shape, &unknown, &mut writer)?,
            }
            scanner.finish()?;
        }
        let labels = labels.get_mut(..count).unwrap_or_default();
        sort(source, labels);
        let names = Names { source, labels };
        let twin = names.labels.windows(2).find_map(|pair| match pair {
            [first, second] if name_of(source, *first) == name_of(source, *second) => Some(*second),
            _ => None,
        });
        if let Some([start, ..]) = twin {
            return Err(Diagnostic {
                position: size(u32::from_le_bytes(start)),
                problem: Problem::DuplicateName,
            });
        }
        let definition = Self {
            names,
            length: writer.position(),
        };
        definition.translate(&mut Writer::measuring())?;
        Ok(definition)
    }

    #[must_use]
    pub const fn length(&self) -> usize {
        self.length
    }

    pub fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.nest(writer.position(), |writer| {
            let has_signature = self.translate(writer)?;
            if !has_signature || self.length < HEADER_LENGTH {
                return Ok(());
            }
            let length = u32::try_from(self.length)?;
            writer.overwrite(LENGTH_POSITION, &length.to_le_bytes())?;
            if writer.written().starts_with(UNSEALED.as_bytes()) {
                return Ok(());
            }
            writer.overwrite(CHECKSUM_POSITION, &[0])?;
            let checksum = complement(writer.written());
            writer.overwrite(CHECKSUM_POSITION, &[checksum])
        })
    }

    fn translate(&self, writer: &mut Writer<'_>) -> Outcome<bool> {
        let mut scanner = Scanner {
            source: self.names.source,
            position: 0,
        };
        let mut first = None;
        while let Some(name) = scanner.field()? {
            first = first.or(Some(name));
            let shape = shape(name).unwrap_or(Shape::Label);
            scanner.value(shape, &self.names, writer)?;
            scanner.finish()?;
        }
        Ok(first.is_some_and(|name| is_same(name, SIGNATURE)))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Listing<'data> {
    table: &'data [u8],
}

fn spelling(text: &[u8]) -> Option<&str> {
    let is_plain = |byte: &u8| matches!(byte, b' '..=b'~') && *byte != b'"';
    let text = str::from_utf8(text).ok()?.trim_end_matches('\0');
    text.bytes().all(|byte| is_plain(&byte)).then_some(text)
}

fn is_sealed(table: &[u8]) -> bool {
    let length = table.get(LENGTH_POSITION..);
    let length = length.and_then(<[u8]>::first_chunk).copied();
    table.len() >= HEADER_LENGTH
        && length.map(u32::from_le_bytes).map(size) == Some(table.len())
        && (table.starts_with(UNSEALED.as_bytes()) || sum(table) == 0)
}

impl<'data> Listing<'data> {
    #[must_use]
    pub const fn new(table: &'data [u8]) -> Self {
        Self { table }
    }

    fn header(&self) -> impl Iterator<Item = (&'static str, Shape, &'data [u8])> {
        let count = if self.table.starts_with(UNSEALED.as_bytes()) {
            UNSEALED_FIELDS
        } else {
            HEADER_FIELDS
        };
        let mut rest = self.table;
        FIELDS.iter().take(count).map_while(move |(name, shape)| {
            let (Shape::Number { width } | Shape::Characters { width }) = *shape else {
                return None;
            };
            let (field, following) = rest.split_at_checked(width)?;
            rest = following;
            Some((*name, *shape, field))
        })
    }
}

impl Display for Listing<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let has_header = is_sealed(self.table)
            && self.header().all(|(_, shape, field)| {
                matches!(shape, Shape::Number { .. }) || spelling(field).is_some()
            });
        let mut content = self.table;
        for (name, shape, field) in self.header().take_while(|_| has_header) {
            write!(formatter, "{name:>NAME_WIDTH$} : ")?;
            if let Shape::Characters { .. } = shape {
                write!(formatter, "\"{}\"", spelling(field).unwrap_or_default())?;
            } else {
                let mut bytes = field.iter().rev();
                bytes.try_for_each(|byte| write!(formatter, "{byte:02X}"))?;
            }
            formatter.write_char('\n')?;
            content = content.get(field.len()..).unwrap_or_default();
        }
        for row in content.chunks(ROW) {
            write!(formatter, "{:>NAME_WIDTH$} :", "Buffer")?;
            let mut bytes = row.iter();
            bytes.try_for_each(|byte| write!(formatter, " {byte:02X}"))?;
            formatter.write_char('\n')?;
        }
        Ok(())
    }
}
