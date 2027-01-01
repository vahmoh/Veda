// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Field lists in source text: units, gaps, offsets, access changes and connections.

use core::fmt::{self, Write};

use crate::foundation::name::Segment;
use crate::language::document::diagnostic::{Diagnostic, Outcome, Problem};
use crate::language::grammar::construct::{self, Construct};
use crate::language::lexicon::lexeme::{Lexeme, Symbol};
use crate::language::lexicon::vocabulary::{self, ACCESS_ATTRIBUTES, ACCESS_TYPES, Vocabulary};
use crate::language::syntax::parser::{Parser, Phase};
use crate::language::syntax::printer::{Digits, Printer};
use crate::language::syntax::tree::{Kind, Node};

const OFFSET: &str = "Offset";
const ACCESS: &str = "AccessAs";
const CONNECTION: &str = "Connection";

const LONGEST_FIELD: u64 = 0x0FFF_FFFF;
const LONGEST_LIST: u64 = 0xFFFF_FFFF;
const HIGHEST_ACCESS: u64 = 0x0F;
const BITS_PER_BYTE: u64 = 8;

pub(crate) const fn pack_access([kind, attribute, length]: [u8; 3]) -> u64 {
    u64::from_le_bytes([kind, attribute, length, 0, 0, 0, 0, 0])
}

pub(crate) const fn unpack_access(value: u64) -> [u8; 3] {
    let [kind, attribute, length, ..] = value.to_le_bytes();
    [kind, attribute, length]
}

impl Parser<'_, '_> {
    pub(crate) fn field(&mut self, list: Node) -> Outcome<Option<Node>> {
        let position = self.start;
        if self.eat(Symbol::Comma)? {
            let bits = self.plain_number(LONGEST_LIST)?;
            self.gap(list, bits, position)?;
            return self.follow();
        }
        let Lexeme::Word(word) = self.lexeme else {
            return Err(self.problem(Problem::Expected("a field")));
        };
        self.advance()?;
        if !self.eat(Symbol::OpenParenthesis)? {
            let name = construct::name(word).and_then(|name| Segment::parse(name).ok());
            let name = name.ok_or(Diagnostic {
                position,
                problem: Problem::InvalidName,
            })?;
            self.expect(Symbol::Comma)?;
            let bits = self.plain_number(LONGEST_FIELD)?;
            let unit = self.tree.add_segment(Kind::Unit, name, position)?;
            self.tree.set_value(unit, bits);
            self.attach(unit);
            self.move_on(list, bits);
            return self.follow();
        }
        if word.eq_ignore_ascii_case(CONNECTION) {
            self.open(Kind::Connection, Phase::Parameters, 0, position)?;
            return Ok(None);
        }
        if word.eq_ignore_ascii_case(OFFSET) {
            let offset = self.plain_number(u64::MAX)?;
            let target = offset.saturating_mul(BITS_PER_BYTE);
            let bits = target.checked_sub(self.tree.value(list));
            let bits = bits.ok_or(Diagnostic {
                position,
                problem: Problem::BackwardOffset,
            })?;
            if bits != 0 {
                self.gap(list, bits, position)?;
            }
        } else if word.eq_ignore_ascii_case(ACCESS) {
            self.access(position)?;
        } else {
            return Err(Diagnostic {
                position,
                problem: Problem::MisplacedTerm,
            });
        }
        self.expect(Symbol::CloseParenthesis)?;
        self.follow()
    }

    fn move_on(&mut self, list: Node, bits: u64) {
        let position = self.tree.value(list).saturating_add(bits);
        self.tree.set_value(list, position);
    }

    fn gap(&mut self, list: Node, bits: u64, position: usize) -> Outcome<()> {
        self.move_on(list, bits);
        if self.tree.value(list) > LONGEST_LIST {
            return Err(Diagnostic {
                position,
                problem: Problem::ValueOutOfRange,
            });
        }
        let mut remaining = bits;
        while remaining > LONGEST_FIELD {
            self.leaf(Kind::Gap, LONGEST_FIELD, position)?;
            remaining = remaining.saturating_sub(LONGEST_FIELD);
        }
        self.leaf(Kind::Gap, remaining, position)?;
        Ok(())
    }

    fn access(&mut self, position: usize) -> Outcome<()> {
        let kind = self.keyword(ACCESS_TYPES, HIGHEST_ACCESS)?;
        let mut attribute = 0;
        let mut length = 0;
        if self.eat(Symbol::Comma)? && !self.is_next(Symbol::CloseParenthesis) {
            attribute = self.keyword(ACCESS_ATTRIBUTES, u8::MAX.into())?;
            if self.eat(Symbol::OpenParenthesis)? {
                length = self.plain_number(u8::MAX.into())?;
                self.expect(Symbol::CloseParenthesis)?;
            }
        }
        let parts = [kind, attribute, length].map(|part| part.try_into().unwrap_or(u8::MAX));
        self.leaf(Kind::Access, pack_access(parts), position)?;
        Ok(())
    }

    fn keyword(&mut self, vocabulary: Vocabulary, maximum: u64) -> Outcome<u64> {
        if let Lexeme::Word(word) = self.lexeme
            && let Some(value) = vocabulary::value(vocabulary, word)
        {
            self.advance()?;
            return Ok(value);
        }
        self.plain_number(maximum)
    }

    pub(crate) fn plain_number(&mut self, maximum: u64) -> Outcome<u64> {
        let value = match self.lexeme {
            Lexeme::Integer(value) => Some(value),
            Lexeme::Word(word) => match construct::find(word) {
                Some(Construct::Integer(value)) => Some(value.min(maximum)),
                _ => None,
            },
            _ => None,
        };
        let value = value.ok_or_else(|| self.problem(Problem::Expected("a number")))?;
        if value > maximum {
            return Err(self.problem(Problem::ValueOutOfRange));
        }
        self.advance()?;
        Ok(value)
    }
}

impl Printer<'_, '_, '_, '_> {
    pub(crate) fn entry(&mut self, node: Node) -> fmt::Result {
        let value = self.tree.value(node);
        match self.tree.kind(node) {
            Kind::Unit => {
                self.offset = self.offset.saturating_add(value);
                self.segment(self.tree.segment(node), construct::is_value)?;
                write!(self, ", {value}")
            }
            Kind::Gap => {
                self.offset = self.offset.saturating_add(value);
                if value >= BITS_PER_BYTE && self.offset.is_multiple_of(BITS_PER_BYTE) {
                    write!(self, "{OFFSET} ({})", Digits(self.offset / BITS_PER_BYTE))
                } else {
                    write!(self, ", {value}")
                }
            }
            Kind::Access => self.access(value),
            _ => {
                write!(self, "{CONNECTION} (")?;
                self.connection(node)?;
                self.write_char(')')
            }
        }
    }

    fn access(&mut self, value: u64) -> fmt::Result {
        let [kind, attribute, length] = unpack_access(value);
        write!(self, "{ACCESS} (")?;
        self.number(ACCESS_TYPES, kind.into())?;
        if (attribute, length) != (0, 0) {
            self.write_str(", ")?;
            self.number(ACCESS_ATTRIBUTES, attribute.into())?;
        }
        if length != 0 {
            write!(self, " ({})", Digits(length.into()))?;
        }
        self.write_char(')')
    }
}
