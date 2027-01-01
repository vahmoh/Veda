// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Constants written in a notation of their own: identifiers, wide texts and physical locations.

use core::fmt::Write;

use crate::bytecode::operation::Operation;
use crate::foundation::identifier::{CompressedIdentifier, UniversallyUniqueIdentifier};
use crate::foundation::layout::wide;
use crate::language::document::diagnostic::{Diagnostic, Outcome, Problem};
use crate::language::grammar::construct::Notation;
use crate::language::grammar::resource::{extract, insert};
use crate::language::lexicon::lexeme::{Lexeme, Symbol};
use crate::language::lexicon::literal::{Characters, quote};
use crate::language::lexicon::vocabulary::{
    self, HORIZONTAL_POSITIONS, PANELS, SHAPES, VERTICAL_POSITIONS, Vocabulary,
};
use crate::language::syntax::parser::Parser;
use crate::language::syntax::printer::{Digits, LINE, Printer, SHORTEST_TEXT, Written};
use crate::language::syntax::tree::{Kind, Node};

const LOCATION: [u8; 4] = *b"_PLD";
const LOCATION_LENGTH: usize = 20;
const SHORT_LOCATION_LENGTH: usize = 16;
const REVISION_WIDTH: u32 = 7;
const FIRST_LONG_REVISION: u64 = 2;
const DEFAULT_REVISION: u64 = 2;
const VERSION_BYTE: usize = 7;
const VARIANT_BYTE: usize = 8;

#[derive(Clone, Copy, Debug)]
struct Attribute {
    word: &'static str,
    low: u32,
    width: u32,
    vocabulary: Vocabulary,
}

macro_rules! attributes {
    ($($word:ident = $low:literal $width:literal $($vocabulary:ident)?,)*) => {
        const ATTRIBUTES: &[Attribute] = &[$(Attribute {
            word: stringify!($word),
            low: $low,
            width: $width,
            vocabulary: attributes!(@vocabulary $($vocabulary)?),
        },)*];
    };
    (@vocabulary) => { &[] };
    (@vocabulary $vocabulary:ident) => { $vocabulary };
}

attributes! {
    PLD_Revision = 0 7,
    PLD_IgnoreColor = 7 1,
    PLD_Red = 8 8,
    PLD_Green = 16 8,
    PLD_Blue = 24 8,
    PLD_Width = 32 16,
    PLD_Height = 48 16,
    PLD_UserVisible = 64 1,
    PLD_Dock = 65 1,
    PLD_Lid = 66 1,
    PLD_Panel = 67 3 PANELS,
    PLD_VerticalPosition = 70 2 VERTICAL_POSITIONS,
    PLD_HorizontalPosition = 72 2 HORIZONTAL_POSITIONS,
    PLD_Shape = 74 4 SHAPES,
    PLD_GroupOrientation = 78 1,
    PLD_GroupToken = 79 8,
    PLD_GroupPosition = 87 8,
    PLD_Bay = 95 1,
    PLD_Ejectable = 96 1,
    PLD_EjectRequired = 97 1,
    PLD_CabinetNumber = 98 8,
    PLD_CardCageNumber = 106 8,
    PLD_Reference = 114 1,
    PLD_Rotation = 115 4,
    PLD_Order = 119 5,
    PLD_Reserved = 124 4,
    PLD_VerticalOffset = 128 16,
    PLD_HorizontalOffset = 144 16,
}

const fn location_length(revision: u64) -> usize {
    if revision < FIRST_LONG_REVISION {
        SHORT_LOCATION_LENGTH
    } else {
        LOCATION_LENGTH
    }
}

impl Parser<'_, '_> {
    pub(crate) fn notation(&mut self, notation: Notation, position: usize) -> Outcome<Node> {
        self.expect(Symbol::OpenParenthesis)?;
        let node = if notation == Notation::Location {
            self.location(position)?
        } else {
            self.spelled(notation, position)?
        };
        self.expect(Symbol::CloseParenthesis)?;
        Ok(node)
    }

    fn spelled(&mut self, notation: Notation, position: usize) -> Outcome<Node> {
        let Lexeme::Text(text) = self.lexeme else {
            return Err(self.problem(Problem::Expected("a text")));
        };
        let invalid = self.problem(Problem::InvalidIdentifier);
        let node = match notation {
            Notation::CompressedIdentifier => {
                let identifier = CompressedIdentifier::parse(text).map_err(|_| invalid)?;
                self.leaf(Kind::Integer, identifier.value().into(), position)?
            }
            Notation::UniqueIdentifier => {
                let identifier = UniversallyUniqueIdentifier::parse(text).map_err(|_| invalid)?;
                self.buffer(position, identifier.as_bytes())?
            }
            _ => {
                let mut characters = Characters::spelled(text.as_bytes());
                if !characters.is_valid() {
                    return Err(self.problem(Problem::InvalidEscape));
                }
                let buffer = self.buffer(position, &[])?;
                let length = characters
                    .clone()
                    .count()
                    .saturating_add(1)
                    .saturating_mul(2);
                if let (Some(count), Some(run)) = (self.tree.first(buffer), self.tree.last(buffer))
                {
                    self.tree.set_value(count, wide(length));
                    characters.try_for_each(|character| self.tree.extend(run, &[character, 0]))?;
                    self.tree.extend(run, &[0, 0])?;
                }
                buffer
            }
        };
        self.advance()?;
        Ok(node)
    }

    fn buffer(&mut self, position: usize, bytes: &[u8]) -> Outcome<Node> {
        let buffer = self.leaf(Kind::Operation(Operation::Buffer), 0, position)?;
        let length = wide(bytes.len());
        let count = self.tree.add_leaf(Kind::Integer, length, position)?;
        self.tree.append(buffer, count);
        let run = self.tree.add_leaf(Kind::Data, 0, position)?;
        self.tree.append(buffer, run);
        self.tree.extend(run, bytes)?;
        Ok(buffer)
    }

    fn location(&mut self, position: usize) -> Outcome<Node> {
        let mut bytes = [0; LOCATION_LENGTH];
        let mut revision = None;
        while !self.is_next(Symbol::CloseParenthesis) {
            let attribute = match self.lexeme {
                Lexeme::Word(word) => ATTRIBUTES
                    .iter()
                    .find(|attribute| attribute.word.eq_ignore_ascii_case(word)),
                _ => None,
            };
            let attribute =
                attribute.ok_or_else(|| self.problem(Problem::Expected("a location attribute")))?;
            self.advance()?;
            self.expect(Symbol::Assign)?;
            let value = self.attribute_value(attribute)?;
            if attribute.low == 0 {
                revision = Some(value);
            } else {
                insert(&mut bytes, attribute.low, attribute.width, value);
            }
            if !self.is_next(Symbol::CloseParenthesis) {
                self.expect(Symbol::Comma)?;
            }
        }
        let revision = revision.unwrap_or(DEFAULT_REVISION);
        insert(&mut bytes, 0, REVISION_WIDTH, revision);
        let location = bytes.get(..location_length(revision));
        self.buffer(position, location.unwrap_or_default())
    }

    fn attribute_value(&mut self, attribute: &Attribute) -> Outcome<u64> {
        let Lexeme::Text(text) = self.lexeme else {
            let unused = u64::BITS.saturating_sub(attribute.width);
            return self.plain_number(u64::MAX.wrapping_shr(unused));
        };
        let value = vocabulary::value(attribute.vocabulary, text);
        let value = value.ok_or(Diagnostic {
            position: self.start,
            problem: Problem::InvalidIdentifier,
        })?;
        self.advance()?;
        Ok(value)
    }
}

fn unique(bytes: &[u8]) -> Option<UniversallyUniqueIdentifier> {
    let identifier = UniversallyUniqueIdentifier::from_bytes(bytes.try_into().ok()?);
    let version = bytes.get(VERSION_BYTE)?.wrapping_shr(4);
    let variant = bytes.get(VARIANT_BYTE)?.wrapping_shr(6);
    (matches!(version, 1..=5) && variant == 2).then_some(identifier)
}

fn unicode(bytes: &[u8]) -> Option<&[[u8; 2]]> {
    let (pairs, excess) = bytes.as_chunks();
    let (end, text) = pairs.split_last()?;
    let is_printable = text
        .iter()
        .all(|[low, high]| *high == 0 && matches!(low, b' '..=b'~'));
    let is_text = excess.is_empty() && *end == [0, 0] && text.len() >= SHORTEST_TEXT;
    (is_text && is_printable).then_some(text)
}

impl Printer<'_, '_, '_, '_> {
    pub(crate) fn notation(&mut self, buffer: Node) -> Written<bool> {
        let tree = self.tree;
        let count = tree.first(buffer).and_then(|count| tree.integer(count));
        let length = self.content_length(buffer);
        if count != Some(wide(length)) {
            return Ok(false);
        }
        if self.template(buffer)? {
            return Ok(true);
        }
        let run = tree.last(buffer).map(|run| tree.bytes(run));
        let bytes = run.filter(|run| run.len() == length).unwrap_or_default();
        if self.subject(buffer) == Some(LOCATION) {
            return self.location(bytes);
        }
        if let Some(identifier) = unique(bytes) {
            write!(self, "ToUUID (\"{identifier}\")")?;
        } else if let Some(text) = unicode(bytes) {
            self.write_str("Unicode (")?;
            quote(text.iter().map(|[low, _]| *low), self)?;
            self.write_char(')')?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    fn location(&mut self, bytes: &[u8]) -> Written<bool> {
        let revision = extract(bytes, 0, REVISION_WIDTH);
        if bytes.len() != location_length(revision) {
            return Ok(false);
        }
        self.write_str("ToPLD ")?;
        self.open('(', LINE)?;
        for attribute in ATTRIBUTES {
            let value = extract(bytes, attribute.low, attribute.width);
            if value == 0 && attribute.low != 0 {
                continue;
            }
            self.item()?;
            write!(self, "{} = ", attribute.word)?;
            match vocabulary::word(attribute.vocabulary, value) {
                Some(word) => write!(self, "\"{word}\"")?,
                None => write!(self, "{}", Digits(value))?,
            }
        }
        self.close(')')?;
        Ok(true)
    }
}
