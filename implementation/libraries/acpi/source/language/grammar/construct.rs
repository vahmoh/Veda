// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The words and operators that denote terms, and what each of them expects.

use core::cmp::Ordering;

use crate::bytecode::operation::{Argument, MOST_ARGUMENTS, Operation};
use crate::language::grammar::resource;
use crate::language::lexicon::lexeme::Symbol;
use crate::language::lexicon::vocabulary::{
    ACCESS_TYPES, LOCK_RULES, MATCH_OPERATORS, OBJECT_TYPES, REGION_SPACES, SERIALIZATION_RULES,
    UPDATE_RULES, Vocabulary,
};
use crate::language::syntax::tree::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Construct {
    Term(Kind),
    Negation(Operation),
    Integer(u64),
    Local(u8),
    Argument(u8),
    Debug,
    Revision,
    ElseIf,
    Notation(Notation),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notation {
    CompressedIdentifier,
    UniqueIdentifier,
    WideText,
    Location,
}

macro_rules! operations {
    ($($word:ident = $operation:ident,)*) => {
        const OPERATIONS: &[(&str, Operation)] = &[$((stringify!($word), Operation::$operation),)*];

        pub(crate) const fn word(operation: Operation) -> &'static str {
            match operation {
                $(Operation::$operation => stringify!($word),)*
                Operation::VariablePackage => "Package",
            }
        }
    };
}

operations! {
    Acquire = Acquire,
    Add = Add,
    Alias = Alias,
    And = And,
    BankField = BankField,
    Break = Break,
    BreakPoint = BreakPoint,
    Buffer = Buffer,
    Concatenate = Concatenate,
    ConcatenateResTemplate = ConcatenateResources,
    CondRefOf = ConditionalReferenceOf,
    Continue = Continue,
    CopyObject = CopyObject,
    CreateBitField = CreateBitField,
    CreateByteField = CreateByteField,
    CreateDWordField = CreateDoubleWordField,
    CreateField = CreateField,
    CreateQWordField = CreateQuadWordField,
    CreateWordField = CreateWordField,
    DataTableRegion = DataTableRegion,
    Decrement = Decrement,
    DerefOf = Dereference,
    Device = Device,
    Divide = Divide,
    Else = Else,
    Event = Event,
    External = External,
    Fatal = Fatal,
    Field = Field,
    FindSetLeftBit = FindSetLeftBit,
    FindSetRightBit = FindSetRightBit,
    FromBCD = FromBinaryCodedDecimal,
    If = If,
    Increment = Increment,
    Index = Index,
    IndexField = IndexField,
    LAnd = LogicalAnd,
    LEqual = LogicalEqual,
    LGreater = LogicalGreater,
    LLess = LogicalLess,
    LNot = LogicalNot,
    Load = Load,
    LoadTable = LoadTable,
    LOr = LogicalOr,
    Match = Match,
    Method = Method,
    Mid = Middle,
    Mod = Modulo,
    Multiply = Multiply,
    Mutex = Mutex,
    Name = Name,
    NAnd = NotAnd,
    Noop = NoOperation,
    NOr = NotOr,
    Not = Not,
    Notify = Notify,
    ObjectType = ObjectType,
    OperationRegion = OperationRegion,
    Or = Or,
    Package = Package,
    PowerResource = PowerResource,
    Processor = Processor,
    RefOf = ReferenceOf,
    Release = Release,
    Reset = Reset,
    Return = Return,
    Scope = Scope,
    ShiftLeft = ShiftLeft,
    ShiftRight = ShiftRight,
    Signal = Signal,
    SizeOf = SizeOf,
    Sleep = Sleep,
    Stall = Stall,
    Store = Store,
    Subtract = Subtract,
    ThermalZone = ThermalZone,
    Timer = Timer,
    ToBCD = ToBinaryCodedDecimal,
    ToBuffer = ToBuffer,
    ToDecimalString = ToDecimalString,
    ToHexString = ToHexadecimalString,
    ToInteger = ToInteger,
    ToString = ToString,
    Unload = Unload,
    Wait = Wait,
    While = While,
    XOr = ExclusiveOr,
}

const MACROS: &[(&str, Construct)] = &[
    ("Case", Construct::Term(Kind::Case)),
    ("Debug", Construct::Debug),
    ("Default", Construct::Term(Kind::Default)),
    ("DefinitionBlock", Construct::Term(Kind::Block)),
    (
        "EisaId",
        Construct::Notation(Notation::CompressedIdentifier),
    ),
    ("ElseIf", Construct::ElseIf),
    ("For", Construct::Term(Kind::For)),
    ("Fprintf", Construct::Term(Kind::PrintTo)),
    ("Function", Construct::Term(Kind::Function)),
    ("LGreaterEqual", Construct::Negation(Operation::LogicalLess)),
    ("LLessEqual", Construct::Negation(Operation::LogicalGreater)),
    ("LNotEqual", Construct::Negation(Operation::LogicalEqual)),
    ("One", Construct::Integer(1)),
    ("Ones", Construct::Integer(u64::MAX)),
    ("Printf", Construct::Term(Kind::Print)),
    ("RawDataBuffer", Construct::Term(Kind::RawData)),
    ("ResourceTemplate", Construct::Term(Kind::Template)),
    ("Revision", Construct::Revision),
    ("Switch", Construct::Term(Kind::Switch)),
    ("ToPLD", Construct::Notation(Notation::Location)),
    ("ToUUID", Construct::Notation(Notation::UniqueIdentifier)),
    ("Unicode", Construct::Notation(Notation::WideText)),
    ("Zero", Construct::Integer(0)),
];

fn compare(left: &str, right: &str) -> Ordering {
    let [left, right] =
        [left, right].map(|text| text.bytes().map(|byte| byte.to_ascii_lowercase()));
    left.cmp(right)
}

fn look_up<Value: Copy>(entries: &[(&str, Value)], word: &str) -> Option<Value> {
    let position = entries.binary_search_by(|(entry, _)| compare(entry, word));
    let entry = position.ok().and_then(|position| entries.get(position));
    entry.map(|(_, value)| *value)
}

pub(crate) fn is_value(word: &str) -> bool {
    matches!(
        find(word),
        Some(
            Construct::Integer(_)
                | Construct::Local(_)
                | Construct::Argument(_)
                | Construct::Debug
                | Construct::Revision
        )
    )
}

pub(crate) fn name(word: &str) -> Option<&str> {
    let escaped = word.strip_prefix(ESCAPE);
    escaped.or_else(|| Some(word).filter(|word| !is_value(word)))
}

pub(crate) fn find(word: &str) -> Option<Construct> {
    let numbered = |prefix: &str, count: u8| {
        let (start, digit) = word.split_at_checked(prefix.len())?;
        let number = digit.parse().ok().filter(|number| *number < count)?;
        (start.eq_ignore_ascii_case(prefix) && digit.len() == 1).then_some(number)
    };
    look_up(OPERATIONS, word)
        .map(|operation| Construct::Term(Kind::Operation(operation)))
        .or_else(|| look_up(MACROS, word))
        .or_else(|| numbered("Local", 8).map(Construct::Local))
        .or_else(|| numbered("Arg", MOST_ARGUMENTS).map(Construct::Argument))
}

pub(crate) fn negated(operation: Operation) -> Option<&'static str> {
    let entry = MACROS
        .iter()
        .find(|(_, construct)| *construct == Construct::Negation(operation));
    entry.map(|(word, _)| *word)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Number {
    pub vocabulary: Vocabulary,
    pub shift: u32,
    pub width: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Counting {
    Unused,
    Separate,
    Merged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Expectation {
    Term,
    Variadic,
    Data,
    Number(Number),
    Name,
    Text,
    Types(Counting),
    Connection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Absence {
    Forbidden,
    Omitted,
    Integer(u64),
    Text,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Parameter {
    pub expectation: Expectation,
    pub absence: Absence,
}

pub(crate) const ESCAPE: char = '.';

impl Parameter {
    const TERM: Self = Self::required(Expectation::Term);
    const OPTIONAL: Self = Self::required(Expectation::Term).or(Absence::Omitted);
    const DATA: Self = Self::required(Expectation::Data);
    const NAME: Self = Self::required(Expectation::Name);
    const TEXT: Self = Self::required(Expectation::Text);
    const PATH: Self = Self::required(Expectation::Term).or(Absence::Text);
    const VARIADIC: Self = Self::required(Expectation::Variadic).or(Absence::Nothing);
    const TYPES: Self = Self::required(Expectation::Types(Counting::Unused)).or(Absence::Nothing);
    const COUNTED_TYPES: Self =
        Self::required(Expectation::Types(Counting::Separate)).or(Absence::Omitted);
    const MERGED_TYPES: Self =
        Self::required(Expectation::Types(Counting::Merged)).or(Absence::Nothing);
    const CONNECTION: Self = Self::required(Expectation::Connection);

    const fn required(expectation: Expectation) -> Self {
        Self {
            expectation,
            absence: Absence::Forbidden,
        }
    }

    const fn number(shift: u32, width: u32) -> Self {
        Self::choice(&[], shift, width)
    }

    const fn choice(vocabulary: Vocabulary, shift: u32, width: u32) -> Self {
        Self::required(Expectation::Number(Number {
            vocabulary,
            shift,
            width,
        }))
    }

    const fn or(self, absence: Absence) -> Self {
        Self { absence, ..self }
    }

    const fn defaulted(self, value: u64) -> Self {
        self.or(Absence::Integer(value))
    }

    const fn of(argument: Argument) -> Option<Self> {
        match argument {
            Argument::Term | Argument::Object | Argument::SuperName => Some(Self::TERM),
            Argument::Target => Some(Self::OPTIONAL),
            Argument::Name => Some(Self::NAME),
            Argument::Byte => Some(Self::number(0, 8)),
            Argument::Word => Some(Self::number(0, 16)),
            Argument::DoubleWord => Some(Self::number(0, 32)),
            Argument::Terms | Argument::Fields | Argument::Bytes | Argument::Elements => None,
        }
    }

    fn of_field(field: &resource::Field) -> Option<Self> {
        let absence = field.default.map_or(Absence::Forbidden, Absence::Integer);
        Some(match field.content {
            resource::Content::Number(vocabulary) => {
                Self::choice(vocabulary, 0, field.width).or(absence)
            }
            resource::Content::Index => Self::number(0, field.width).or(Absence::Omitted),
            resource::Content::Source | resource::Content::Label => Self::TEXT.or(Absence::Omitted),
            resource::Content::Vendor => Self::DATA.or(Absence::Omitted),
            resource::Content::Name => Self::NAME.or(Absence::Omitted),
            resource::Content::Copy(_) => return None,
        })
    }
}

const ACCESS: Parameter = Parameter::choice(ACCESS_TYPES, 0, 4).defaulted(0);
const LOCK: Parameter = Parameter::choice(LOCK_RULES, 4, 1).defaulted(0);
const UPDATE: Parameter = Parameter::choice(UPDATE_RULES, 5, 2).defaulted(0);
const COMPARISON: Parameter = Parameter::choice(MATCH_OPERATORS, 0, 8);

const fn parameters(kind: Kind) -> Option<&'static [Parameter]> {
    Some(match kind {
        Kind::Operation(operation) => return special_parameters(operation),
        Kind::Block => {
            const {
                &[
                    Parameter::TEXT,
                    Parameter::TEXT,
                    Parameter::number(0, 8),
                    Parameter::TEXT,
                    Parameter::TEXT,
                    Parameter::number(0, 32),
                ]
            }
        }
        Kind::Connection => const { &[Parameter::CONNECTION] },
        Kind::Function => const { &[Parameter::NAME, Parameter::TYPES, Parameter::COUNTED_TYPES] },
        Kind::Switch => const { &[Parameter::TERM] },
        Kind::Case => const { &[Parameter::DATA] },
        Kind::For => {
            const {
                &[
                    Parameter::OPTIONAL,
                    Parameter::OPTIONAL,
                    Parameter::OPTIONAL,
                ]
            }
        }
        Kind::Print => const { &[Parameter::TEXT, Parameter::VARIADIC] },
        Kind::PrintTo => const { &[Parameter::TERM, Parameter::TEXT, Parameter::VARIADIC] },
        Kind::RawData => const { &[Parameter::OPTIONAL] },
        _ => const { &[] },
    })
}

const fn special_parameters(operation: Operation) -> Option<&'static [Parameter]> {
    Some(match operation {
        Operation::Name => const { &[Parameter::NAME, Parameter::DATA] },
        Operation::Buffer | Operation::Package | Operation::VariablePackage => {
            const { &[Parameter::OPTIONAL] }
        }
        Operation::Method => {
            const {
                &[
                    Parameter::NAME,
                    Parameter::number(0, 3).defaulted(0),
                    Parameter::choice(SERIALIZATION_RULES, 3, 1).defaulted(0),
                    Parameter::number(4, 4).defaulted(0),
                    Parameter::TYPES,
                    Parameter::MERGED_TYPES,
                ]
            }
        }
        Operation::External => {
            const {
                &[
                    Parameter::NAME,
                    Parameter::choice(OBJECT_TYPES, 0, 8).defaulted(0),
                    Parameter::TYPES,
                    Parameter::COUNTED_TYPES,
                ]
            }
        }
        Operation::Match => {
            const {
                &[
                    Parameter::TERM,
                    COMPARISON,
                    Parameter::TERM,
                    COMPARISON,
                    Parameter::TERM,
                    Parameter::TERM,
                ]
            }
        }
        Operation::ToString => {
            const {
                &[
                    Parameter::TERM,
                    Parameter::TERM.defaulted(u64::MAX),
                    Parameter::OPTIONAL,
                ]
            }
        }
        Operation::Return => const { &[Parameter::TERM.defaulted(0)] },
        Operation::LoadTable => {
            const {
                &[
                    Parameter::TERM,
                    Parameter::TERM,
                    Parameter::TERM,
                    Parameter::PATH,
                    Parameter::PATH,
                    Parameter::TERM.defaulted(0),
                ]
            }
        }
        Operation::Mutex => const { &[Parameter::NAME, Parameter::number(0, 4).defaulted(0)] },
        Operation::Processor => {
            const {
                &[
                    Parameter::NAME,
                    Parameter::number(0, 8),
                    Parameter::number(0, 32).defaulted(0),
                    Parameter::number(0, 8).defaulted(0),
                ]
            }
        }
        Operation::OperationRegion => {
            const {
                &[
                    Parameter::NAME,
                    Parameter::choice(REGION_SPACES, 0, 8),
                    Parameter::TERM,
                    Parameter::TERM,
                ]
            }
        }
        Operation::Field => const { &[Parameter::NAME, ACCESS, LOCK, UPDATE] },
        Operation::IndexField => {
            const { &[Parameter::NAME, Parameter::NAME, ACCESS, LOCK, UPDATE] }
        }
        Operation::BankField => {
            const {
                &[
                    Parameter::NAME,
                    Parameter::NAME,
                    Parameter::TERM,
                    ACCESS,
                    LOCK,
                    UPDATE,
                ]
            }
        }
        _ => return None,
    })
}

pub(crate) fn parameter(kind: Kind, index: u8) -> Option<Parameter> {
    if let Kind::Macro(number) = kind {
        let fields = resource::macro_at(number)?.fields;
        return fields.get(usize::from(index)).and_then(Parameter::of_field);
    }
    match (parameters(kind), kind) {
        (Some(parameters), _) => parameters.get(usize::from(index)).copied().or_else(|| {
            let last = parameters.last().copied();
            last.filter(|last| last.expectation == Expectation::Variadic)
        }),
        (None, Kind::Operation(operation)) => {
            let mut arguments = operation.signature().arguments();
            arguments.nth(index.into()).and_then(Parameter::of)
        }
        _ => None,
    }
}

pub(crate) fn numbers(kind: Kind, child: usize) -> impl Iterator<Item = Number> {
    let mut children = 0_usize;
    let parameters = (0..=u8::MAX).map_while(move |index| parameter(kind, index));
    parameters.filter_map(move |parameter| {
        let number = match parameter.expectation {
            Expectation::Number(number) => Some(number),
            _ => None,
        };
        let is_packed = number.is_some_and(|number| number.shift != 0);
        children = children.saturating_add((!is_packed).into());
        number.filter(|_| children == child.saturating_add(1))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum List {
    Absent,
    Blocks,
    Terms,
    Elements,
    Fields,
    Cases,
    Descriptors,
    Numbers { bytes: u8 },
}

pub(crate) fn list(kind: Kind) -> List {
    match kind {
        Kind::Program => List::Blocks,
        Kind::Block | Kind::Function | Kind::Case | Kind::Default | Kind::For => List::Terms,
        Kind::Switch => List::Cases,
        Kind::Template => List::Descriptors,
        Kind::RawData => List::Numbers { bytes: 1 },
        Kind::Operation(operation) => match operation.signature().arguments().last() {
            Some(Argument::Terms) => List::Terms,
            Some(Argument::Elements) => List::Elements,
            Some(Argument::Fields) => List::Fields,
            Some(Argument::Bytes) => List::Numbers { bytes: 1 },
            _ => List::Absent,
        },
        Kind::Macro(number) => match resource::macro_at(number).map(|entry| entry.list) {
            Some(resource::List::Lines { .. }) => List::Numbers { bytes: 1 },
            Some(resource::List::Numbers { bytes }) => List::Numbers { bytes },
            Some(resource::List::Descriptors) => List::Descriptors,
            _ => List::Absent,
        },
        _ => List::Absent,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Binary,
    Negated,
    Assignment,
    Compound,
    Prefix,
    Postfix,
    Brackets,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Operator {
    pub operation: Operation,
    pub precedence: u8,
    pub form: Form,
}

pub(crate) const ASSIGNMENT: u8 = 1;
pub(crate) const PREFIX: u8 = 12;
pub(crate) const POSTFIX: u8 = 13;
pub(crate) const TIGHTEST: u8 = u8::MAX;

macro_rules! operators {
    ($($symbol:ident = $operation:ident $form:ident $precedence:expr,)*) => {
        const OPERATORS: &[(Symbol, Operator)] = &[$((Symbol::$symbol, Operator {
            operation: Operation::$operation,
            precedence: $precedence,
            form: Form::$form,
        }),)*];

        pub(crate) const fn operator(symbol: Symbol) -> Option<Operator> {
            match symbol {
                $(Symbol::$symbol => Some(Operator {
                    operation: Operation::$operation,
                    precedence: $precedence,
                    form: Form::$form,
                }),)*
                _ => None,
            }
        }
    };
}

operators! {
    Assign = Store Assignment ASSIGNMENT,
    AddAssign = Add Compound ASSIGNMENT,
    SubtractAssign = Subtract Compound ASSIGNMENT,
    MultiplyAssign = Multiply Compound ASSIGNMENT,
    DivideAssign = Divide Compound ASSIGNMENT,
    RemainderAssign = Modulo Compound ASSIGNMENT,
    ShiftLeftAssign = ShiftLeft Compound ASSIGNMENT,
    ShiftRightAssign = ShiftRight Compound ASSIGNMENT,
    AndAssign = And Compound ASSIGNMENT,
    ExclusiveOrAssign = ExclusiveOr Compound ASSIGNMENT,
    OrAssign = Or Compound ASSIGNMENT,
    EitherTrue = LogicalOr Binary 2,
    BothTrue = LogicalAnd Binary 3,
    Or = Or Binary 4,
    ExclusiveOr = ExclusiveOr Binary 5,
    And = And Binary 6,
    Equal = LogicalEqual Binary 7,
    NotEqual = LogicalEqual Negated 7,
    Less = LogicalLess Binary 8,
    Greater = LogicalGreater Binary 8,
    LessOrEqual = LogicalGreater Negated 8,
    GreaterOrEqual = LogicalLess Negated 8,
    ShiftLeft = ShiftLeft Binary 9,
    ShiftRight = ShiftRight Binary 9,
    Add = Add Binary 10,
    Subtract = Subtract Binary 10,
    Multiply = Multiply Binary 11,
    Divide = Divide Binary 11,
    Remainder = Modulo Binary 11,
    Complement = Not Prefix PREFIX,
    Negate = LogicalNot Prefix PREFIX,
    Increment = Increment Postfix POSTFIX,
    Decrement = Decrement Postfix POSTFIX,
    OpenBracket = Index Brackets TIGHTEST,
}

pub(crate) fn symbol(operation: Operation, form: Form) -> Option<(&'static str, u8)> {
    let mut operators = OPERATORS.iter();
    let entry =
        operators.find(|(_, operator)| operator.operation == operation && operator.form == form);
    entry.map(|(symbol, operator)| (symbol.spelling(), operator.precedence))
}
