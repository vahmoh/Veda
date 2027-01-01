// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Every failure the library can report, as one small copyable value.

use core::fmt::{self, Display, Formatter};
use core::num::TryFromIntError;

pub type Result<Value, Failure = Error> = core::result::Result<Value, Failure>;

macro_rules! errors {
    (
        located { $($located:ident = $located_code:literal, $located_text:literal;)* }
        plain { $($plain:ident = $plain_code:literal, $plain_text:literal;)* }
    ) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum Error {
            $($located { position: usize },)*
            $($plain,)*
        }

        impl Error {
            #[must_use]
            pub const fn position(self) -> Option<usize> {
                match self {
                    $(Self::$located { position })|* => Some(position),
                    _ => None,
                }
            }

            pub(crate) const fn relative_to(self, start: usize) -> Self {
                match self {
                    $(Self::$located { position } => Self::$located {
                        position: position.saturating_sub(start),
                    },)*
                    _ => self,
                }
            }

            pub(crate) const fn displaced_by(self, start: usize) -> Self {
                match self {
                    $(Self::$located { position } => Self::$located {
                        position: position.saturating_add(start),
                    },)*
                    _ => self,
                }
            }

            const fn description(self) -> &'static str {
                match self {
                    $(Self::$located { .. } => $located_text,)*
                    $(Self::$plain => $plain_text,)*
                }
            }

            pub(crate) fn pack(self) -> u64 {
                let position = self.position().unwrap_or_default();
                let position = u64::try_from(position).unwrap_or(u64::MAX);
                let code = match self {
                    $(Self::$located { .. } => $located_code,)*
                    $(Self::$plain => $plain_code,)*
                };
                position.wrapping_shl(u8::BITS) | code
            }

            pub(crate) fn unpack(bits: u64) -> Self {
                let position = usize::try_from(bits.wrapping_shr(u8::BITS)).unwrap_or(usize::MAX);
                match bits & u64::from(u8::MAX) {
                    $($located_code => Self::$located { position },)*
                    $($plain_code => Self::$plain,)*
                    _ => Self::InvalidInstruction,
                }
            }
        }
    };
}

errors! {
    located {
        UnexpectedEnd = 1, "the data ends before the structure does";
        InvalidStructure = 2, "the data violates the specification";
        InvalidSyntax = 3, "the source text violates the grammar";
    }
    plain {
        InvalidText = 4, "the text does not spell a valid name or identifier";
        SignatureMismatch = 5, "the signature names a different structure";
        ChecksumMismatch = 6, "the bytes do not sum to zero";
        InsufficientSpace = 7, "the output does not fit into the supplied memory";
        ValueOutOfRange = 8, "a value does not fit into its field";
        UndefinedName = 9, "the name does not exist in the namespace";
        DuplicateName = 10, "the name already exists in the namespace";
        UnexpectedType = 11, "the object has the wrong type for this operation";
        UninitializedValue = 12, "the object has never been assigned a value";
        IndexOutOfBounds = 13, "the index lies outside of the object";
        DivisionByZero = 14, "the divisor is zero";
        InvalidInstruction = 15, "the byte does not encode a valid instruction here";
        MutexOrder = 16, "the mutex violates the synchronization level order";
        MutexNotOwned = 17, "the mutex is released by a task that does not own it";
        MemoryExhausted = 18, "the machine has no memory left";
        OperationsExhausted = 19, "the task used up its operation budget";
        TimeExhausted = 20, "the task used up its time budget";
        Deadlock = 21, "every task waits for an event that can never happen";
        StaleHandle = 22, "the handle refers to an object that no longer exists";
        Unsupported = 23, "the host does not support the requested access";
        Pending = 24, "the requested access has not completed yet";
        DeviceFailure = 25, "the hardware failed to complete the requested access";
        Cancelled = 26, "the task was dismissed before it finished";
    }
}

impl Display for Error {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.description())?;
        self.position()
            .map_or(Ok(()), |position| write!(formatter, " at byte {position}"))
    }
}

impl core::error::Error for Error {}

impl From<TryFromIntError> for Error {
    fn from(_: TryFromIntError) -> Self {
        Self::ValueOutOfRange
    }
}
