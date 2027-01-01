// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The words, numbers, texts and symbols of source text, found without copying anything.

use crate::foundation::numeral;
use crate::foundation::slice::length_through;
use crate::language::document::diagnostic::{Diagnostic, Outcome, Problem};

macro_rules! symbols {
    ($($symbol:ident = $spelling:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Symbol {
            $($symbol,)*
        }

        impl Symbol {
            pub(crate) fn find(text: &str) -> Option<Self> {
                $(
                    if text.starts_with($spelling) {
                        return Some(Self::$symbol);
                    }
                )*
                None
            }

            pub(crate) const fn spelling(self) -> &'static str {
                match self {
                    $(Self::$symbol => $spelling,)*
                }
            }
        }
    };
}

symbols! {
    Comma = ",",
    OpenParenthesis = "(",
    CloseParenthesis = ")",
    OpenBrace = "{",
    CloseBrace = "}",
    OpenBracket = "[",
    CloseBracket = "]",
    Semicolon = ";",
    ShiftLeftAssign = "<<=",
    ShiftRightAssign = ">>=",
    Equal = "==",
    NotEqual = "!=",
    LessOrEqual = "<=",
    GreaterOrEqual = ">=",
    BothTrue = "&&",
    EitherTrue = "||",
    ShiftLeft = "<<",
    ShiftRight = ">>",
    Increment = "++",
    Decrement = "--",
    AddAssign = "+=",
    SubtractAssign = "-=",
    MultiplyAssign = "*=",
    DivideAssign = "/=",
    RemainderAssign = "%=",
    AndAssign = "&=",
    OrAssign = "|=",
    ExclusiveOrAssign = "^=",
    Assign = "=",
    Less = "<",
    Greater = ">",
    Add = "+",
    Subtract = "-",
    Multiply = "*",
    Divide = "/",
    Remainder = "%",
    And = "&",
    Or = "|",
    ExclusiveOr = "^",
    Complement = "~",
    Negate = "!",
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lexeme<'source> {
    Word(&'source str),
    Integer(u64),
    Text(&'source str),
    Symbol(Symbol),
    End,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Lexer<'source> {
    source: &'source str,
    position: usize,
    follows_operand: bool,
}

const fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

impl<'source> Lexer<'source> {
    pub(crate) const fn new(source: &'source str) -> Self {
        Self {
            source,
            position: 0,
            follows_operand: false,
        }
    }

    pub(crate) fn next(&mut self) -> Outcome<(usize, Lexeme<'source>)> {
        self.skip_blanks()?;
        let start = self.position;
        let rest = self.rest();
        let lexeme = match rest.as_bytes() {
            [] => Lexeme::End,
            [b'"', ..] => self.text()?,
            [b'0'..=b'9', ..] => self.integer()?,
            [first, ..] if is_word(*first) || matches!(first, b'\\' | b'.') => self.word(),
            [b'^', ..] if self.is_ascending() => self.word(),
            _ => self.symbol()?,
        };
        self.follows_operand = match lexeme {
            Lexeme::Symbol(symbol) => matches!(
                symbol,
                Symbol::CloseParenthesis | Symbol::CloseBracket | Symbol::CloseBrace
            ),
            _ => true,
        };
        Ok((start, lexeme))
    }

    fn rest(&self) -> &'source str {
        self.source.get(self.position..).unwrap_or_default()
    }

    fn advance(&mut self, length: usize) -> &'source str {
        let taken = self.rest().get(..length).unwrap_or_default();
        self.position = self.position.saturating_add(taken.len());
        taken
    }

    const fn problem(&self, problem: Problem) -> Diagnostic {
        Diagnostic {
            position: self.position,
            problem,
        }
    }

    fn skip_blanks(&mut self) -> Outcome<()> {
        loop {
            let rest = self.rest();
            let blank = rest.len().saturating_sub(rest.trim_ascii_start().len());
            self.advance(blank);
            let rest = self.rest();
            let length = if rest.starts_with("//") {
                rest.find('\n').unwrap_or(rest.len())
            } else if let Some(comment) = rest.strip_prefix("/*") {
                let length = length_through(comment.as_bytes(), b"*/");
                length
                    .ok_or_else(|| self.problem(Problem::UnterminatedComment))?
                    .saturating_add(2)
            } else {
                return Ok(());
            };
            self.advance(length);
        }
    }

    fn is_ascending(&self) -> bool {
        let before = self.source.as_bytes().get(..self.position);
        let is_adjacent = before
            .and_then(<[u8]>::last)
            .is_some_and(|byte| is_word(*byte) || matches!(byte, b')' | b']' | b'"'));
        let following = self.rest().as_bytes().get(1);
        let is_prefix = following.is_some_and(|byte| is_word(*byte) || *byte == b'^');
        !self.follows_operand || (is_prefix && !is_adjacent)
    }

    fn word(&mut self) -> Lexeme<'source> {
        let rest = self.rest();
        let path = rest.strip_prefix('.').unwrap_or(rest);
        let relative = path.trim_start_matches('^');
        let names = path.strip_prefix('\\').unwrap_or(relative);
        let length = names
            .bytes()
            .take_while(|byte| is_word(*byte) || *byte == b'.')
            .count();
        let prefix = rest.len().saturating_sub(names.len());
        Lexeme::Word(self.advance(prefix.saturating_add(length)))
    }

    fn integer(&mut self) -> Outcome<Lexeme<'source>> {
        let invalid = self.problem(Problem::InvalidNumber);
        let length = self
            .rest()
            .bytes()
            .take_while(|byte| is_word(*byte))
            .count();
        let (digits, radix) = match self.advance(length).as_bytes() {
            [b'0', b'x' | b'X', digits @ ..] => (digits, 16),
            digits @ [b'0', _, ..] => (digits, 8),
            digits => (digits, 10),
        };
        let number = numeral::whole(digits, radix);
        number.map(Lexeme::Integer).ok_or(invalid)
    }

    fn text(&mut self) -> Outcome<Lexeme<'source>> {
        let unterminated = self.problem(Problem::UnterminatedText);
        self.advance(1);
        let mut is_escaped = false;
        let length = self
            .rest()
            .bytes()
            .position(|byte| {
                let is_end = byte == b'"' && !is_escaped;
                is_escaped = byte == b'\\' && !is_escaped;
                is_end
            })
            .ok_or(unterminated)?;
        let text = self.advance(length);
        self.advance(1);
        Ok(Lexeme::Text(text))
    }

    fn symbol(&mut self) -> Outcome<Lexeme<'source>> {
        let symbol =
            Symbol::find(self.rest()).ok_or_else(|| self.problem(Problem::UnexpectedCharacter))?;
        self.advance(symbol.spelling().len());
        Ok(Lexeme::Symbol(symbol))
    }
}
