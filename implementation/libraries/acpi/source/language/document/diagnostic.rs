// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// What can be wrong with a program: the problem itself and the byte at which it was noticed.

use core::fmt::{self, Display, Formatter};

use crate::foundation::error::Error;

pub(crate) type Outcome<Value> = Result<Value, Diagnostic>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Diagnostic {
    pub position: usize,
    pub problem: Problem,
}

macro_rules! problems {
    ($($problem:ident = $text:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum Problem {
            Expected(&'static str),
            Invalid(Error),
            $($problem,)*
        }

        impl Display for Problem {
            fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
                match self {
                    Self::Expected(item) => write!(formatter, "expected {item}"),
                    Self::Invalid(error) => write!(formatter, "{error}"),
                    $(Self::$problem => formatter.write_str($text),)*
                }
            }
        }
    };
}

problems! {
    UnexpectedCharacter = "this character has no meaning here",
    UnterminatedComment = "the comment never ends",
    UnterminatedText = "the text never ends",
    InvalidNumber = "this is not a number of at most 64 bits",
    InvalidEscape = "this is not an escape sequence",
    InvalidName = "this is neither a name nor a word of the language",
    InvalidIdentifier = "the text does not spell an identifier",
    NotConstant = "only constant expressions are possible here",
    ValueOutOfRange = "the value does not fit here",
    TooManyArguments = "there are too many arguments",
    TooFewArguments = "there are too few arguments",
    MisplacedTerm = "this term cannot stand here",
    MisplacedBreak = "there is no loop to leave",
    MisplacedElse = "there is no condition to complement",
    MisplacedEnd = "there are no dependent functions to end",
    MissingEnd = "the dependent functions never end",
    BackwardOffset = "the offset lies before the current field",
    NestedTooDeeply = "the names are nested too deeply",
    OutOfMemory = "the supplied memory is too small for this program",
    UndefinedName = "the name is not declared before its use",
    DuplicateName = "the name is declared more than once",
    UnknownReservedName = "names that begin with an underscore are reserved for the specification",
    WrongArgumentCount = "a different number of arguments is expected here",
    WrongType = "an object of a different type is expected here",
    NotCallable = "only methods can be called",
    NotAssignable = "a value cannot be stored here",
    MissingResult = "the specification requires a result on every path",
    UnusedResult = "the result is never used",
    UnreachableTerm = "this term is never reached",
    MissingValue = "the variable has no value yet",
    WrongIdentity = "a device needs either _HID or _ADR, but not both",
    WrongAccess = "this region prescribes a different access type",
    WrongResource = "the values of this resource contradict the specification",
    OutsideRegion = "the field reaches beyond its region",
}

impl Diagnostic {
    pub(crate) const fn caused_by(error: Error, position: usize) -> Self {
        Self {
            position: match error.position() {
                Some(located) => located,
                None => position,
            },
            problem: match error {
                Error::InsufficientSpace => Problem::OutOfMemory,
                error => Problem::Invalid(error),
            },
        }
    }
}

impl Display for Diagnostic {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self.problem {
            Problem::Invalid(error) if error.position().is_some() => write!(formatter, "{error}"),
            problem => write!(formatter, "{problem} at byte {}", self.position),
        }
    }
}

impl core::error::Error for Diagnostic {}

impl From<Diagnostic> for Error {
    fn from(diagnostic: Diagnostic) -> Self {
        match diagnostic.problem {
            Problem::Invalid(error) => error,
            Problem::OutOfMemory => Self::InsufficientSpace,
            _ => Self::InvalidSyntax {
                position: diagnostic.position,
            },
        }
    }
}
