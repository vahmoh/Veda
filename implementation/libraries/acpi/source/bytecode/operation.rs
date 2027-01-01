// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The catalogue of every machine language operation: its encoding and the operands it expects.

use core::iter::successors;

macro_rules! arguments {
    ($($argument:ident = $code:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Argument {
            $($argument = $code,)*
        }

        impl Argument {
            pub(crate) const fn code(self) -> u32 {
                match self {
                    $(Self::$argument => $code,)*
                }
            }

            pub(crate) const fn from_code(code: u32) -> Option<Self> {
                match code {
                    $($code => Some(Self::$argument),)*
                    _ => None,
                }
            }
        }
    };
}

arguments! {
    Term = 1,
    Object = 2,
    SuperName = 3,
    Target = 4,
    Name = 5,
    Byte = 6,
    Word = 7,
    DoubleWord = 8,
    Terms = 9,
    Fields = 10,
    Bytes = 11,
    Elements = 12,
}

impl Argument {
    pub(crate) const fn is_list(self) -> bool {
        matches!(
            self,
            Self::Terms | Self::Fields | Self::Bytes | Self::Elements
        )
    }
}

pub(crate) const MOST_ARGUMENTS: u8 = 7;
pub(crate) const LONGEST_STALL: u64 = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Signature(u32);

impl Signature {
    #[must_use]
    pub const fn new(arguments: &[Argument]) -> Self {
        let mut packed = 0_u32;
        let mut remaining = arguments;
        while let [preceding @ .., last] = remaining {
            packed = packed.wrapping_shl(4) | last.code();
            remaining = preceding;
        }
        Self(packed)
    }

    #[must_use]
    pub fn of_method(arguments: u8) -> Self {
        let absent = u32::from(MOST_ARGUMENTS).saturating_sub(arguments.into());
        Self(0x0111_1111_u32.wrapping_shr(absent.wrapping_mul(4)))
    }

    pub(crate) const fn preceded_by(self, argument: Argument) -> Self {
        Self(self.0.wrapping_shl(4) | argument.code())
    }

    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    #[must_use]
    pub const fn first(self) -> Option<Argument> {
        Argument::from_code(self.0 & 0x0F)
    }

    #[must_use]
    pub const fn rest(self) -> Self {
        Self(self.0.wrapping_shr(4))
    }

    pub fn arguments(self) -> impl Iterator<Item = Argument> {
        successors(Some(self), |signature| Some(signature.rest())).map_while(Self::first)
    }
}

macro_rules! catalogue {
    ($($operation:ident = $encoding:literal [$($argument:ident)*])*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Operation {
            $($operation,)*
        }

        impl Operation {
            pub const ALL: &'static [Self] = &[$(Self::$operation,)*];

            const fn search(encoding: u16) -> Option<Self> {
                match encoding {
                    $($encoding => Some(Self::$operation),)*
                    _ => None,
                }
            }

            #[must_use]
            pub const fn encoding(self) -> u16 {
                match self {
                    $(Self::$operation => $encoding,)*
                }
            }

            #[inline]
            pub(crate) const fn number(self) -> u8 {
                match self {
                    $(Self::$operation => const { Self::place($encoding) },)*
                }
            }

            #[inline]
            pub(crate) fn from_number(number: u8) -> Option<Self> {
                Self::ALL.get(usize::from(number)).copied()
            }

            const SIGNATURES: &'static [Signature] =
                &[$(Signature::new(&[$(Argument::$argument,)*]),)*];
        }
    };
}

catalogue! {
    Alias = 0x06 [Name Name]
    Name = 0x08 [Name Term]
    Scope = 0x10 [Name Terms]
    Buffer = 0x11 [Term Bytes]
    Package = 0x12 [Byte Elements]
    VariablePackage = 0x13 [Term Elements]
    Method = 0x14 [Name Byte Terms]
    External = 0x15 [Name Byte Byte]
    Store = 0x70 [Term SuperName]
    ReferenceOf = 0x71 [Object]
    Add = 0x72 [Term Term Target]
    Concatenate = 0x73 [Term Term Target]
    Subtract = 0x74 [Term Term Target]
    Increment = 0x75 [SuperName]
    Decrement = 0x76 [SuperName]
    Multiply = 0x77 [Term Term Target]
    Divide = 0x78 [Term Term Target Target]
    ShiftLeft = 0x79 [Term Term Target]
    ShiftRight = 0x7A [Term Term Target]
    And = 0x7B [Term Term Target]
    NotAnd = 0x7C [Term Term Target]
    Or = 0x7D [Term Term Target]
    NotOr = 0x7E [Term Term Target]
    ExclusiveOr = 0x7F [Term Term Target]
    Not = 0x80 [Term Target]
    FindSetLeftBit = 0x81 [Term Target]
    FindSetRightBit = 0x82 [Term Target]
    Dereference = 0x83 [Term]
    ConcatenateResources = 0x84 [Term Term Target]
    Modulo = 0x85 [Term Term Target]
    Notify = 0x86 [SuperName Term]
    SizeOf = 0x87 [SuperName]
    Index = 0x88 [Term Term Target]
    Match = 0x89 [Term Byte Term Byte Term Term]
    CreateDoubleWordField = 0x8A [Term Term Name]
    CreateWordField = 0x8B [Term Term Name]
    CreateByteField = 0x8C [Term Term Name]
    CreateBitField = 0x8D [Term Term Name]
    ObjectType = 0x8E [Object]
    CreateQuadWordField = 0x8F [Term Term Name]
    LogicalAnd = 0x90 [Term Term]
    LogicalOr = 0x91 [Term Term]
    LogicalNot = 0x92 [Term]
    LogicalEqual = 0x93 [Term Term]
    LogicalGreater = 0x94 [Term Term]
    LogicalLess = 0x95 [Term Term]
    ToBuffer = 0x96 [Term Target]
    ToDecimalString = 0x97 [Term Target]
    ToHexadecimalString = 0x98 [Term Target]
    ToInteger = 0x99 [Term Target]
    ToString = 0x9C [Term Term Target]
    CopyObject = 0x9D [Term Object]
    Middle = 0x9E [Term Term Term Target]
    Continue = 0x9F []
    If = 0xA0 [Term Terms]
    Else = 0xA1 [Terms]
    While = 0xA2 [Term Terms]
    NoOperation = 0xA3 []
    Return = 0xA4 [Term]
    Break = 0xA5 []
    BreakPoint = 0xCC []
    Mutex = 0x5B01 [Name Byte]
    Event = 0x5B02 [Name]
    ConditionalReferenceOf = 0x5B12 [Object Target]
    CreateField = 0x5B13 [Term Term Term Name]
    LoadTable = 0x5B1F [Term Term Term Term Term Term]
    Load = 0x5B20 [Name Target]
    Stall = 0x5B21 [Term]
    Sleep = 0x5B22 [Term]
    Acquire = 0x5B23 [SuperName Word]
    Signal = 0x5B24 [SuperName]
    Wait = 0x5B25 [SuperName Term]
    Reset = 0x5B26 [SuperName]
    Release = 0x5B27 [SuperName]
    FromBinaryCodedDecimal = 0x5B28 [Term Target]
    ToBinaryCodedDecimal = 0x5B29 [Term Target]
    Unload = 0x5B2A [SuperName]
    Fatal = 0x5B32 [Byte DoubleWord Term]
    Timer = 0x5B33 []
    OperationRegion = 0x5B80 [Name Byte Term Term]
    Field = 0x5B81 [Name Byte Fields]
    Device = 0x5B82 [Name Terms]
    Processor = 0x5B83 [Name Byte DoubleWord Byte Terms]
    PowerResource = 0x5B84 [Name Byte Word Terms]
    ThermalZone = 0x5B85 [Name Terms]
    IndexField = 0x5B86 [Name Name Byte Fields]
    BankField = 0x5B87 [Name Name Term Byte Fields]
    DataTableRegion = 0x5B88 [Name Term Term Term]
}

const PRIMARY: [Option<Operation>; 256] = Operation::list(0x00);
const EXTENDED: [Option<Operation>; 256] = Operation::list(0x5B);

impl Operation {
    const fn place(encoding: u16) -> u8 {
        let mut place = 0_u8;
        let mut remaining = Self::ALL;
        while let [operation, rest @ ..] = remaining {
            if operation.encoding() == encoding {
                return place;
            }
            place = place.wrapping_add(1);
            remaining = rest;
        }
        place
    }

    #[inline]
    #[must_use]
    pub fn signature(self) -> Signature {
        let signature = Self::SIGNATURES.get(usize::from(self.number()));
        signature.copied().unwrap_or_default()
    }

    const fn list(prefix: u8) -> [Option<Self>; 256] {
        let mut operations = [None; 256];
        let mut remaining = operations.as_mut_slice();
        let mut byte = 0_u8;
        while let [operation, rest @ ..] = remaining {
            *operation = Self::search(u16::from_be_bytes([prefix, byte]));
            byte = byte.wrapping_add(1);
            remaining = rest;
        }
        operations
    }

    #[inline]
    pub(crate) fn primary(byte: u8) -> Option<Self> {
        PRIMARY.get(usize::from(byte)).copied().flatten()
    }

    #[inline]
    pub(crate) fn extended(byte: u8) -> Option<Self> {
        EXTENDED.get(usize::from(byte)).copied().flatten()
    }

    #[must_use]
    pub fn from_encoding(encoding: u16) -> Option<Self> {
        match encoding.to_be_bytes() {
            [0x00, byte] => Self::primary(byte),
            [0x5B, byte] => Self::extended(byte),
            _ => None,
        }
    }

    #[must_use]
    pub const fn is_enclosed(self) -> bool {
        matches!(
            self,
            Self::Scope
                | Self::Buffer
                | Self::Package
                | Self::VariablePackage
                | Self::Method
                | Self::If
                | Self::Else
                | Self::While
                | Self::Field
                | Self::Device
                | Self::Processor
                | Self::PowerResource
                | Self::ThermalZone
                | Self::IndexField
                | Self::BankField
        )
    }

    #[must_use]
    pub const fn is_scope(self) -> bool {
        matches!(
            self,
            Self::Scope
                | Self::Device
                | Self::Method
                | Self::Processor
                | Self::PowerResource
                | Self::ThermalZone
        )
    }

    #[must_use]
    pub const fn is_statement(self) -> bool {
        matches!(
            self,
            Self::Alias
                | Self::Name
                | Self::Scope
                | Self::Method
                | Self::External
                | Self::Notify
                | Self::CreateDoubleWordField
                | Self::CreateWordField
                | Self::CreateByteField
                | Self::CreateBitField
                | Self::CreateQuadWordField
                | Self::CreateField
                | Self::Continue
                | Self::If
                | Self::Else
                | Self::While
                | Self::NoOperation
                | Self::Return
                | Self::Break
                | Self::BreakPoint
                | Self::Mutex
                | Self::Event
                | Self::Stall
                | Self::Sleep
                | Self::Signal
                | Self::Reset
                | Self::Release
                | Self::Unload
                | Self::Fatal
                | Self::OperationRegion
                | Self::Field
                | Self::Device
                | Self::Processor
                | Self::PowerResource
                | Self::ThermalZone
                | Self::IndexField
                | Self::BankField
                | Self::DataTableRegion
        )
    }

    #[must_use]
    pub const fn fits(self, place: Argument) -> bool {
        match place {
            Argument::Terms => true,
            Argument::Term | Argument::Elements => !self.is_statement(),
            Argument::Object | Argument::SuperName | Argument::Target => {
                matches!(self, Self::Index | Self::Dereference | Self::ReferenceOf)
            }
            _ => false,
        }
    }
}
