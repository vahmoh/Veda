// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The test crate root: it mirrors the library module by module and holds the tools the tests share.

use std::fmt::Debug;
use std::sync::LazyLock;

use acpi::bytecode::assembly::{Buffer, Invocation, Operands, Package, Term};
use acpi::bytecode::attribute::{AccessType, FieldFlags, MethodFlags, UpdateRule};
use acpi::bytecode::decoder::Resolver;
use acpi::bytecode::field::FieldEntry;
use acpi::bytecode::length::PackageLength;
use acpi::bytecode::operation::{Argument, Operation};
use acpi::bytecode::token::Token;
use acpi::foundation::address::AddressSpace;
use acpi::foundation::checksum;
use acpi::foundation::layout::Layout;
use acpi::foundation::name::{Path, Segment};
use acpi::foundation::reader::Reader;
use acpi::foundation::text::FixedText;
use acpi::foundation::writer::Writer;
use acpi::language::document::diagnostic::{Diagnostic, Problem};
use acpi::machine::state::Limits;
use acpi::table::system::header::{Description, HEADER_LENGTH, Identity};
use acpi::{Error, Machine, Node, Object, Platform, Program, Result, Table};

use crate::machine::host::{Pendulum, Simulator};

mod bytecode {
    mod arithmetic;
    mod assembly;
    mod attribute;
    mod decoder;
    mod field;
    mod length;
    mod operation;
    mod token;
}

mod device {
    mod configuration {
        mod bridge;
        mod capability;
        mod dependency;
        mod function;
        mod interrupt;
        mod locality;
        mod property;
        mod removal;
        mod resource;
        mod routing;
        mod status;
    }

    mod display {
        mod adapter;
        mod output;
    }

    mod identity {
        mod address;
        mod description;
        mod identifier;
        mod kind;
        mod location;
        mod notification;
    }

    mod platform {
        mod bandwidth;
        mod bus;
        mod clock;
        mod event;
        mod indicator;
        mod inventory;
        mod management;
        mod port;
    }

    mod power {
        mod battery;
        mod meter;
        mod radio;
        mod reference;
        mod resource;
        mod source;
        mod state;
    }

    mod processor {
        mod aggregator;
        mod continuous;
        mod coordination;
        mod idle;
        mod performance;
        mod quantity;
        mod throttling;
    }

    mod sensor {
        mod button;
        mod light;
        mod presence;
    }

    mod storage {
        mod controller;
        mod drive;
        mod floppy;
        mod health;
        mod label;
        mod scrubbing;
    }

    mod thermal {
        mod fan;
        mod relation;
        mod sensor;
        mod temperature;
        mod zone;
    }
}

mod execution {
    mod aggregate;
    mod availability;
    mod conversion;
    mod declaration;
    mod engine;
    mod field;
    mod initialization;
    mod loading;
    mod operator;
    mod region;
    mod service;
    mod storage;
    mod synchronization;
}

mod foundation {
    mod address;
    mod bits;
    mod checksum;
    mod decimal;
    mod error;
    mod identifier;
    mod layout;
    mod list;
    mod name;
    mod numeral;
    mod platform;
    mod reader;
    mod record;
    mod slice;
    mod text;
    mod variant;
    mod writer;
}

mod hardware {
    mod action;
    mod bus;
    mod channel;
    mod clock;
    mod control;
    pub(crate) mod controller;
    mod event;
    pub(crate) mod fixed;
    mod injection;
    mod lock;
    mod mailbox;
    mod map;
    mod memory;
    mod processor;
    mod record;
    mod register;
    mod signal;
    mod sleep;
    mod source;
    mod timer;
    mod watchdog;
}

mod language {
    mod document {
        mod definition;
        mod diagnostic;
        mod inclusion;
        mod program;
    }

    mod grammar {
        mod construct;
        mod field;
        mod resource;
        mod style;
        mod template;
    }

    mod lexicon {
        mod lexeme;
        mod literal;
        mod notation;
        mod predefined;
        mod vocabulary;
    }

    mod semantics {
        mod binding;
        mod constant;
        mod external;
        mod flow;
        mod inspection;
        mod surroundings;
        mod symbol;
        mod typing;
    }

    mod syntax {
        mod builder;
        mod encoder;
        mod lowering;
        mod parser;
        mod printer;
        mod tree;
    }
}

mod machine {
    mod collector;
    mod declaration;
    mod definition;
    pub(crate) mod host;
    mod memory;
    pub(crate) mod namespace;
    mod object;
    mod query;
    mod sequence;
    mod shape;
    mod state;
    mod task;
    mod value;
}

mod resource {
    mod address;
    mod channel;
    mod clock;
    mod descriptor;
    mod interrupt;
    mod pin;
    mod range;
    mod serial;
    mod source;
    mod template;
    mod vendor;
}

mod table {
    mod device {
        mod audio;
        mod battery;
        mod channel;
        mod counter;
        mod embedded;
        mod encryption;
        mod express;
        mod guest;
        mod isolation;
        mod mapping;
        mod remapping;
        mod secure;
        mod sound;
        mod translation;
        mod unified;
        mod virtualization;
    }

    mod diagnosis {
        mod action;
        mod console;
        mod dump;
        mod health;
        mod injection;
        mod node;
        mod performance;
        mod polling;
        mod port;
        mod record;
        mod serialization;
        mod source;
        mod status;
        mod trigger;
        mod watchdog;
    }

    mod firmware {
        mod alert;
        mod boot;
        mod data;
        mod emulation;
        mod fabric;
        mod graphic;
        mod internet;
        mod license;
        mod management;
        mod program;
        mod runtime;
        mod service;
    }

    mod memory {
        mod affinity;
        mod attribute;
        mod coherent;
        mod distance;
        mod link;
        mod module;
        mod persistent;
        mod power;
        mod proximity;
        mod region;
        mod reliability;
        mod scrubbing;
    }

    mod processor {
        mod allocation;
        mod capability;
        mod exception;
        mod idle;
        mod interrupt;
        mod partition;
        mod performance;
        mod quality;
        mod resource;
        mod timer;
        mod topology;
    }

    mod security {
        mod alliance;
        mod key;
        mod launch;
        mod measurement;
        mod mitigation;
        mod module;
        mod processor;
        mod protection;
    }

    mod system {
        mod control;
        mod directory;
        mod fixed;
        mod header;
        mod pointer;
    }
}

macro_rules! translations {
    ($($source:expr => $expected:expr,)*) => {
        $(assert_eq!($crate::compile($source), $crate::assemble(&$expected), "{}", $source);)*
    };
}
pub(crate) use translations;

macro_rules! problems {
    ($($source:expr => $problem:tt $(($detail:expr))?,)*) => {
        $(
            let outcome = $crate::translate(&$crate::block($source));
            assert_eq!(
                outcome.map_err(|diagnostic| diagnostic.problem),
                Err($crate::problems!(@problem $problem $(($detail))?)),
                "{}",
                $source,
            );
        )*
    };
    (@problem { $problem:ident ($detail:expr) }) => {
        acpi::language::document::diagnostic::Problem::$problem($detail)
    };
    (@problem $problem:ident $(($detail:expr))?) => {
        acpi::language::document::diagnostic::Problem::$problem $(($detail))?
    };
}
pub(crate) use problems;

pub(crate) fn path(text: &str) -> Path<'_> {
    Path::parse(text).unwrap()
}

pub(crate) fn block(terms: &str) -> String {
    format!("DefinitionBlock (\"\", \"DSDT\", 2, \"VENDOR\", \"PRODUCT\", 1)\n{{\n{terms}\n}}\n")
}

pub(crate) fn translate(source: &str) -> Result<Vec<u8>, Diagnostic> {
    let mut memory = used_memory(1 << 20);
    let program = Program::parse(source, &(), &mut memory)?;
    Ok(write(&program))
}

pub(crate) fn write(program: &Program<'_, '_>) -> Vec<u8> {
    let block = program.blocks().next().expect("the program has a block");
    let mut table = used_memory(block.length());
    let mut writer = Writer::new(&mut table);
    block.encode(&mut writer).unwrap();
    assert_eq!(writer.position(), block.length());
    checksum::verify(&table).unwrap();
    table
}

pub(crate) fn inspect(terms: &str) -> Vec<(String, Problem)> {
    let source = block(terms);
    let mut memory = used_memory(1 << 16);
    let program = Program::parse(&source, &(), &mut memory).expect(terms);
    let is_letter = |character: char| character.is_alphanumeric() || "_\\^.\"".contains(character);
    let word = |position: usize| {
        let rest = source[position..].split_whitespace().next().unwrap();
        let is_sign = !rest.starts_with(is_letter);
        let characters = rest.chars();
        characters
            .take_while(|character| is_letter(*character) != is_sign)
            .collect()
    };
    let diagnostics = program.inspect();
    let findings = diagnostics.map(|diagnostic| (word(diagnostic.position), diagnostic.problem));
    findings.collect()
}

macro_rules! findings {
    ($($source:literal => $([$word:literal $problem:ident])*;)*) => {
        $(assert_eq!(
            $crate::inspect($source),
            [$((String::from($word), acpi::language::document::diagnostic::Problem::$problem)),*],
            "{}",
            $source
        );)*
    };
}
pub(crate) use findings;

pub(crate) fn print(table: &[u8], names: &impl Resolver) -> String {
    let mut memory = used_memory(1 << 20);
    let program = Program::decode(table, names, &mut memory);
    program.unwrap().to_string()
}

pub(crate) fn print_terms(terms: &impl Term) -> String {
    let text = print(&seal(*b"DSDT", 2, &assemble(terms)), &());
    let body = text.split_once("{\n").expect("the program has a block").1;
    let lines = body
        .lines()
        .map(|line| line.strip_prefix("    ").unwrap_or(line));
    let mut lines: Vec<_> = lines.collect();
    assert_eq!(lines.pop(), Some("}"));
    lines.join("\n")
}

pub(crate) fn assert_canonical(terms: &str) {
    let source = block(terms);
    let mut memory = used_memory(1 << 18);
    let program = Program::parse(&source, &(), &mut memory).expect(terms);
    let indented = terms.replace('\n', "\n    ").replace("\n    \n", "\n\n");
    let start = "DefinitionBlock (\"\", \"DSDT\", 2, \"VENDOR\", \"PRODUCT\", 1) {\n    ";
    assert_eq!(program.to_string(), format!("{start}{indented}\n}}\n"));
    let table = write(&program);
    assert!(is_faithful(&table, &()), "{terms}");
}

pub(crate) fn is_faithful(table: &[u8], names: &impl Resolver) -> bool {
    let mut memory = used_memory(1 << 18);
    let Ok(program) = Program::decode(table, names, &mut memory) else {
        return false;
    };
    let expected = write(&program);
    for text in [format!("{program}"), format!("{program:#}")] {
        let mut memory = used_memory(1 << 18);
        let again = match Program::parse(&text, names, &mut memory) {
            Ok(again) => again,
            Err(diagnostic) => {
                let is_ambiguous = matches!(
                    diagnostic.problem,
                    Problem::WrongArgumentCount | Problem::NotCallable
                );
                assert!(is_ambiguous, "{diagnostic} in {text}");
                return false;
            }
        };
        let table = write(&again);
        assert_eq!(table[..8], expected[..8]);
        assert_eq!(table[10..28], expected[10..28]);
        assert_eq!(table[36..], expected[36..], "{text}");
        assert_eq!(format!("{again}"), format!("{program}"));
        assert_eq!(format!("{again:#}"), format!("{program:#}"));
    }
    true
}

pub(crate) fn rewrite(table: &[u8], names: &impl Resolver) -> Result<Vec<u8>, Diagnostic> {
    let mut memory = used_memory(1 << 20);
    let program = Program::decode(table, names, &mut memory)?;
    Ok(write(&program))
}

pub(crate) fn compile(terms: &str) -> Vec<u8> {
    let source = block(terms);
    match translate(&source) {
        Ok(table) => table[HEADER_LENGTH..].to_vec(),
        Err(diagnostic) => {
            let rest = &source[diagnostic.position..];
            panic!("{diagnostic}: {}", rest.lines().next().unwrap_or_default());
        }
    }
}

macro_rules! outcomes {
    ($($value:expr => $expected:expr,)*) => {
        $(assert_eq!(
            $crate::evaluate(acpi::bytecode::operation::Operation::Return.of(($value,))),
            $expected,
            "{}",
            stringify!($value),
        );)*
    };
}
pub(crate) use outcomes;

macro_rules! runs {
    ($($body:expr => $expected:expr,)*) => {
        $(assert_eq!($crate::run($body), $expected, "{}", $body);)*
    };
}
pub(crate) use runs;

macro_rules! answers {
    (
        $interface:ty, $objects:expr, $(|$other:ident|)?
        $($method:ident($($argument:expr),*) => $answer:expr $(; $record:literal)?,)*
    ) => {{
        let objects = $objects;
        let mut laboratory = $crate::Laboratory::with_device(&objects);
        let (mut machine, host) = laboratory.boot();
        let interface = <$interface>::new($crate::locate(&machine, "DEV0"));
        assert_eq!(interface.node(), $crate::locate(&machine, "DEV0"));
        $(
            let $other =
                acpi::machine::shape::Named::Node($crate::locate(&machine, "DEV1"));
        )?
        $(
            let answer = interface.$method(&mut machine, host $(, $argument)*);
            assert_eq!(answer, Ok(Some($answer)), "{}", stringify!($method));
            $(assert_eq!($crate::recorded(&machine), $record, "{}", stringify!($method));)?
        )*
        let names = $crate::child_names(&machine, interface.node());
        let mut laboratory = $crate::Laboratory::with_device(&());
        let (mut machine, host) = laboratory.boot();
        $(
            let answer = interface.$method(&mut machine, host $(, $argument)*);
            assert_eq!(answer, Ok(None), "{}", stringify!($method));
        )*
        for hostility in $crate::Hostility::ALL {
            let sabotage = $crate::Sabotage { names: &names, hostility };
            let mut laboratory = $crate::Laboratory::with_device(&sabotage);
            let (mut machine, host) = laboratory.boot();
            $(
                let answer = interface.$method(&mut machine, host $(, $argument)*);
                assert!(format!("{answer:?}").len() < 1 << 20, "{}", stringify!($method));
            )*
        }
    }};
}
pub(crate) use answers;

macro_rules! declares {
    ($($kind:ty: $value:expr $(=> $written:expr)?,)*) => {
        $({
            let value: $kind = $value;
            let code = $crate::assemble($crate::name("DATA", value));
            $(assert_eq!(code, $crate::assemble($crate::name("DATA", $written)));)?
            let mut laboratory = $crate::Laboratory::from_code(2, &code);
            let (mut machine, host) = laboratory.boot();
            let node = $crate::locate(&machine, "DATA");
            let object = machine.evaluate(host, node, &[]).unwrap();
            assert_eq!(object.read::<$kind>(), Ok(value));
            assert_eq!($crate::assemble($crate::name("DATA", object)), code);
        })*
    };
}
pub(crate) use declares;

macro_rules! codes {
    ($($kind:ident: $storage:ty { $($variant:ident = $code:literal,)* })*) => {
        $({
            let known: &[($kind, $storage)] = &[$(($kind::$variant, $code)),*];
            for (kind, code) in known {
                assert_eq!($kind::from(*code), *kind);
                assert_eq!(<$storage>::from(*kind), *code, "{kind:?}");
            }
            let unknown = (0..=u8::MAX).map(<$storage>::from);
            for code in unknown.filter(|code| known.iter().all(|(_, known)| known != code)) {
                assert_eq!($kind::from(code), $kind::Unknown(code));
            }
        })*
    };
}
pub(crate) use codes;

macro_rules! positions {
    ($($kind:ident { $($field:ident = $low:literal $(..= $high:literal)?,)* })*) => {
        $($({
            let mask = $crate::mask(&[$low $(, $high)?]);
            let (inside, outside) = ($kind::from_bits(mask), $kind::from_bits(!mask));
            let nothing = $kind::default();
            assert_eq!(inside.to_bits(), Ok(mask), stringify!($field));
            assert_eq!(outside.$field, nothing.$field, stringify!($field));
            let mut rest = inside;
            rest.$field = nothing.$field;
            assert_eq!(rest, nothing, stringify!($field));
        })*)*
    };
}
pub(crate) use positions;

pub(crate) fn mask<Storage: TryFrom<u64, Error: Debug>>(range: &[u32]) -> Storage {
    let (low, high) = (range[0], range[range.len() - 1]);
    let bits = u64::MAX >> (63 - (high - low)) << low;
    bits.try_into().unwrap()
}

macro_rules! wire {
    ($($part:expr),+ $(,)?) => {{
        let mut bytes = Vec::new();
        $($crate::Wire::append_to(&$part, &mut bytes);)+
        bytes
    }};
}
pub(crate) use wire;

pub(crate) trait Wire {
    fn append_to(&self, bytes: &mut Vec<u8>);
}

macro_rules! wires {
    ($($integer:ty)*) => {
        $(
            impl Wire for $integer {
                fn append_to(&self, bytes: &mut Vec<u8>) {
                    bytes.extend(self.to_le_bytes());
                }
            }
        )*
    };
}

wires!(u8 u16 u32 u64);

impl<Part: Wire> Wire for [Part] {
    fn append_to(&self, bytes: &mut Vec<u8>) {
        for part in self {
            part.append_to(bytes);
        }
    }
}

impl<Part: Wire, const LENGTH: usize> Wire for [Part; LENGTH] {
    fn append_to(&self, bytes: &mut Vec<u8>) {
        self.as_slice().append_to(bytes);
    }
}

impl<Part: Wire> Wire for Vec<Part> {
    fn append_to(&self, bytes: &mut Vec<u8>) {
        self.as_slice().append_to(bytes);
    }
}

impl<Part: Wire + ?Sized> Wire for &Part {
    fn append_to(&self, bytes: &mut Vec<u8>) {
        (**self).append_to(bytes);
    }
}

pub(crate) struct Randomness(u64);

impl Randomness {
    pub(crate) const fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub(crate) const fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let first = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let second = (first ^ (first >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        second ^ (second >> 31)
    }

    pub(crate) fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(limit).unwrap()).unwrap()
    }

    pub(crate) fn byte(&mut self) -> u8 {
        self.next().to_le_bytes()[0]
    }
}

pub(crate) fn used_memory(size: usize) -> Vec<u8> {
    static PATTERN: LazyLock<Vec<u8>> = LazyLock::new(|| {
        let mut randomness = Randomness::new(5);
        let numbers = (0..1 << 14).map(|_| u32::try_from(randomness.below(1 << 12)).unwrap());
        numbers.flat_map(u32::to_le_bytes).collect()
    });
    let mut memory = PATTERN.repeat(size / PATTERN.len() + 1);
    memory.truncate(size);
    memory
}

pub(crate) struct Chaos {
    pub(crate) randomness: Randomness,
    pub(crate) budget: usize,
}

impl Chaos {
    const NAMES: [&'static str; 12] = [
        "AAAA",
        "BBBB",
        "CCCC",
        "DDDD",
        "MAIN",
        "\\_SB",
        "^AAAA",
        "\\AAAA",
        "BBBB.CCCC",
        "\\_GL",
        "\\_OSI",
        "\\AAAA.BBBB.CCCC",
    ];

    pub(crate) const fn new(seed: u64) -> Self {
        Self {
            randomness: Randomness::new(seed),
            budget: 0,
        }
    }

    pub(crate) fn code(&mut self, budget: usize) -> Vec<u8> {
        self.budget = budget;
        let mut code = Vec::new();
        while self.budget > 0 {
            self.operation(true, &mut code);
        }
        code
    }

    fn name(&mut self, code: &mut Vec<u8>) {
        let name = Self::NAMES[self.randomness.below(Self::NAMES.len())];
        code.extend(encode(&Path::parse(name).unwrap()));
    }

    fn integer(&mut self) -> u64 {
        match self.randomness.below(6) {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => self.randomness.next(),
            _ => self.randomness.next() % 40,
        }
    }

    fn variable(&mut self, code: &mut Vec<u8>) {
        code.push(0x60 + self.randomness.byte() % 15);
    }

    fn operation(&mut self, is_statement: bool, code: &mut Vec<u8>) {
        self.budget = self.budget.saturating_sub(1);
        let operation = loop {
            let candidate = Operation::ALL[self.randomness.below(Operation::ALL.len())];
            if is_statement || !candidate.is_statement() {
                break candidate;
            }
        };
        code.extend(encode(&Token::Operation(operation)));
        let start = code.len();
        for argument in operation.signature().arguments() {
            self.argument(argument, code);
        }
        if operation.is_enclosed() {
            let length = PackageLength::enclosing(code.len() - start).unwrap();
            code.splice(start..start, encode(&length));
        }
    }

    fn argument(&mut self, argument: Argument, code: &mut Vec<u8>) {
        match argument {
            Argument::Term if self.budget > 0 && self.randomness.below(2) == 0 => {
                self.operation(false, code);
            }
            Argument::Term => match self.randomness.below(8) {
                0..=2 => {
                    let value = self.integer();
                    code.extend(encode(&Token::Integer(value)));
                }
                3 | 4 => self.variable(code),
                5 => code.extend(encode(&Token::String("1F".into()))),
                6 => code.extend(encode(&Token::Debug)),
                _ => self.name(code),
            },
            Argument::Object | Argument::SuperName | Argument::Target => {
                match self.randomness.below(6) {
                    0 if self.budget > 0 => {
                        self.budget -= 1;
                        let choices = [
                            Operation::Index,
                            Operation::Dereference,
                            Operation::ReferenceOf,
                        ];
                        let operation = choices[self.randomness.below(3)];
                        code.extend(encode(&Token::Operation(operation)));
                        for argument in operation.signature().arguments() {
                            self.argument(argument, code);
                        }
                    }
                    1 | 2 => self.variable(code),
                    3 if argument == Argument::Target => code.push(0),
                    4 => code.extend(encode(&Token::Debug)),
                    _ => self.name(code),
                }
            }
            Argument::Name => self.name(code),
            Argument::Byte => {
                let byte =
                    [self.randomness.byte(), self.randomness.byte() % 8][self.randomness.below(2)];
                code.push(byte);
            }
            Argument::Word => code.extend([self.randomness.byte(), 0]),
            Argument::DoubleWord => code.extend([self.randomness.byte(), 0, 0, 0]),
            Argument::Bytes => {
                (0..self.randomness.below(20)).for_each(|_| code.push(self.randomness.byte()));
            }
            Argument::Terms => {
                for _ in 0..self.randomness.below(6) {
                    if self.budget > 0 {
                        self.operation(true, code);
                    }
                }
            }
            Argument::Elements => {
                for _ in 0..self.randomness.below(5) {
                    match self.randomness.below(6) {
                        0 => self.name(code),
                        1 => code.extend(encode(&Token::String("text".into()))),
                        2 => code.extend([0x12, 0x03, 0x01, 0x01]),
                        3 => self.variable(code),
                        4 if self.budget > 0 => self.operation(false, code),
                        _ => {
                            let value = self.integer();
                            code.extend(encode(&Token::Integer(value)));
                        }
                    }
                }
            }
            Argument::Fields => {
                for _ in 0..self.randomness.below(5) {
                    let bits = u32::try_from(self.randomness.below(200)).unwrap();
                    let entry = match self.randomness.below(6) {
                        0 => FieldEntry::Gap { bits },
                        1 => FieldEntry::Access {
                            kind: (self.randomness.byte() % 16).into(),
                            attribute: self.randomness.byte().into(),
                            length: self.randomness.byte(),
                        },
                        2 => FieldEntry::Descriptor(&[1, 2, 3]),
                        _ => unit(
                            ["AAAA", "BBBB", "CCCC", "DDDD"][self.randomness.below(4)],
                            bits,
                        ),
                    };
                    code.extend(encode(&entry));
                }
            }
        }
    }
}

pub(crate) fn encode<'data>(value: &impl Layout<'data>) -> Vec<u8> {
    let mut measure = Writer::measuring();
    measure.write(value).unwrap();
    let mut memory = used_memory(measure.position());
    let mut writer = Writer::new(&mut memory);
    writer.write(value).unwrap();
    writer.finish().to_vec()
}

pub(crate) fn refuse<'data>(value: &impl Layout<'data>) -> Error {
    Writer::measuring().write(value).unwrap_err()
}

pub(crate) fn assert_round_trip<'data, Value: Layout<'data> + PartialEq + Debug>(
    bytes: &'data [u8],
) -> Value {
    let mut reader = Reader::new(bytes);
    let value: Value = reader.read().unwrap();
    assert!(
        reader.is_empty(),
        "{value:?} leaves {} bytes",
        reader.remaining().len()
    );
    assert_eq!(encode(&value), bytes, "{value:?}");
    for length in 0..bytes.len() {
        let mut memory = used_memory(length);
        let outcome = Writer::new(&mut memory).write(&value);
        assert_eq!(outcome, Err(Error::InsufficientSpace), "{length}");
        let mut reader = Reader::new(&bytes[..length]);
        if reader.read::<Value>().is_err() {
            assert_eq!(reader.position(), 0, "{length}");
        }
    }
    value
}

pub(crate) fn assert_encoding<'data, Value: Layout<'data> + PartialEq + Debug>(
    value: &Value,
    bytes: &'data [u8],
) {
    assert_eq!(encode(value), bytes, "{value:?}");
    assert_eq!(assert_round_trip::<Value>(bytes), *value);
}

pub(crate) fn assert_table<'data, Content: Description<'data> + Copy + Debug + PartialEq>(
    content: &Content,
    bytes: &'data [u8],
) {
    let table = Table::new(Identity::default(), *content);
    assert_revision(table.revision, content, bytes);
}

pub(crate) fn assert_revision<'data, Content: Description<'data> + Copy + Debug + PartialEq>(
    revision: u8,
    content: &Content,
    bytes: &'data [u8],
) {
    let table = assert_round_trip::<Table<Content>>(bytes);
    assert_eq!(table.content, *content);
    let identity = Identity {
        manufacturer: FixedText::new(*b"TESTER"),
        product: FixedText::new(*b"HARNESS "),
        product_revision: 1,
        creator: FixedText::new(*b"ACPI"),
        creator_revision: 1,
    };
    let expected = Table {
        revision,
        ..Table::new(identity, *content)
    };
    assert_eq!(encode(&expected), bytes);
    assert_resilience::<Content>(bytes);
}

fn assert_resilience<'data, Content: Description<'data> + Debug>(sound: &[u8]) {
    let mut randomness = Randomness::new(sound.len().try_into().unwrap());
    for _ in 0..100 {
        let mut damaged = sound.to_vec();
        for _ in 0..=randomness.below(4) {
            damage(&mut damaged, HEADER_LENGTH, &mut randomness);
        }
        reseal(&mut damaged);
        let Ok(table) = Table::<Content>::parse(damaged.leak()) else {
            continue;
        };
        let description = format!("{table:?}");
        if Writer::measuring().write(&table).is_err() {
            assert!(description.contains("Err("), "{description}");
            continue;
        }
        let normal = encode(&table).leak();
        let again = Table::<Content>::parse(normal);
        assert_eq!(encode(&again.unwrap()), normal, "{description}");
    }
}

fn damage(bytes: &mut Vec<u8>, start: usize, randomness: &mut Randomness) {
    let position = start + randomness.below(bytes.len() - start + 1);
    let value = [0, 1, 0x7F, 0xFF, randomness.byte()][randomness.below(5)];
    match (bytes.get_mut(position), randomness.below(10)) {
        (Some(_), 0) => bytes.truncate(position),
        (Some(_), 1) => _ = bytes.remove(position),
        (Some(byte), 2..=4) => *byte ^= 1 << randomness.below(8),
        (Some(byte), 5..) => *byte = value,
        _ => bytes.insert(position, value),
    }
}

fn reseal(table: &mut [u8]) {
    let length = u32::try_from(table.len()).unwrap();
    table[4..8].copy_from_slice(&length.to_le_bytes());
    table[9] = 0;
    table[9] = checksum::complement(table);
}

pub(crate) fn register(space: u8, width: u8, offset: u8, access: u8, address: u64) -> Vec<u8> {
    wire![space, width, offset, access, address]
}

pub(crate) fn assemble(terms: impl Term) -> Vec<u8> {
    let mut memory = used_memory(1 << 20);
    let mut writer = Writer::new(&mut memory);
    terms.assemble(Argument::Terms, &mut writer).unwrap();
    writer.finish().to_vec()
}

pub(crate) fn seal(signature: [u8; 4], revision: u8, content: &[u8]) -> Vec<u8> {
    let mut table = wire![
        signature,
        0_u32,
        [revision, 0],
        b"TESTERHARNESS ",
        1_u32,
        b"ACPI",
        1_u32,
        content.to_vec(),
    ];
    reseal(&mut table);
    table
}

pub(crate) fn method(name: &str, arguments: u8, body: impl Term) -> impl Term {
    let flags = MethodFlags {
        arguments,
        is_serialized: false,
        level: 0,
    };
    Operation::Method.of((name, flags, body))
}

pub(crate) fn device(name: &str, body: impl Term) -> impl Term {
    Operation::Device.of((name, body))
}

pub(crate) fn give(value: impl Term) -> impl Term {
    Operation::Return.of((value,))
}

pub(crate) fn name(path: &str, value: impl Term) -> impl Term {
    Operation::Name.of((path, value))
}

pub(crate) fn store(value: impl Term, target: impl Term) -> impl Term {
    Operation::Store.of((value, target))
}

pub(crate) fn invoke<Arguments: Operands>(
    path: &str,
    arguments: Arguments,
) -> Invocation<'_, Arguments> {
    let method = Path::parse(path).unwrap();
    Invocation { method, arguments }
}

pub(crate) fn region(name: &str, space: AddressSpace, address: u64, length: u64) -> impl Term {
    Operation::OperationRegion.of((name, space, address, length))
}

pub(crate) const fn flags(access: AccessType, is_locked: bool, update: UpdateRule) -> FieldFlags {
    FieldFlags {
        access,
        is_locked,
        update,
    }
}

pub(crate) fn unit(name: &str, bits: u32) -> FieldEntry<'static> {
    let name = Segment::parse(name).unwrap();
    FieldEntry::Unit { name, bits }
}

pub(crate) fn duplicate<Value: Clone>(value: &Value) -> Value {
    value.clone()
}

pub(crate) struct Laboratory {
    pub(crate) memory: Vec<u8>,
    pub(crate) host: Simulator,
    pub(crate) tables: Vec<Vec<u8>>,
    pub(crate) limits: Option<Limits>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Hostility {
    Nothing,
    Everything,
    Text,
    NoBytes,
    FewBytes,
    ManyBytes,
    NoElements,
    ManyIntegers,
    ManyTexts,
    ManyBuffers,
    ManyPackages,
}

impl Hostility {
    pub(crate) const ALL: [Self; 11] = [
        Self::Nothing,
        Self::Everything,
        Self::Text,
        Self::NoBytes,
        Self::FewBytes,
        Self::ManyBytes,
        Self::NoElements,
        Self::ManyIntegers,
        Self::ManyTexts,
        Self::ManyBuffers,
        Self::ManyPackages,
    ];
}

impl Term for Hostility {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        const MANY: usize = 40;
        match self {
            Self::Nothing => 0_u8.assemble(place, writer),
            Self::Everything => u64::MAX.assemble(place, writer),
            Self::Text => "TEXT".assemble(place, writer),
            Self::NoBytes => Buffer(&[]).assemble(place, writer),
            Self::FewBytes => Buffer(&[0xFF; 3]).assemble(place, writer),
            Self::ManyBytes => Buffer(&[0x5A; 200]).assemble(place, writer),
            Self::NoElements => Package(()).assemble(place, writer),
            Self::ManyIntegers => Package([u64::MAX; MANY]).assemble(place, writer),
            Self::ManyTexts => Package(["TEXT"; MANY]).assemble(place, writer),
            Self::ManyBuffers => Package([Buffer(&[1; 20]); MANY]).assemble(place, writer),
            Self::ManyPackages => {
                Package([Package([Package([3_u8; 30]); 2]); MANY]).assemble(place, writer)
            }
        }
    }
}

pub(crate) struct Sabotage<'names> {
    pub(crate) names: &'names [Segment],
    pub(crate) hostility: Hostility,
}

impl Term for Sabotage<'_> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        self.names.iter().try_for_each(|name| {
            let object = Operation::Name.of((*name, self.hostility));
            object.assemble(place, writer)
        })
    }
}

struct Recording {
    arguments: u8,
}

impl Term for Recording {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        let journal = Path::parse("\\SEEN")?;
        let vacant = Operation::VariablePackage.of((self.arguments, ()));
        store(vacant, journal).assemble(place, writer)?;
        (0..self.arguments).try_for_each(|position| {
            let element = Operation::Index.of((journal, position, ()));
            store(Token::Argument(position), element).assemble(place, writer)
        })
    }
}

pub(crate) fn recording(name: &str, arguments: u8, answer: impl Term) -> impl Term {
    method(name, arguments, (Recording { arguments }, give(answer)))
}

pub(crate) fn recorded(machine: &Machine<'_>) -> String {
    let node = locate(machine, "SEEN");
    let package = machine.object(node).unwrap().package().unwrap();
    let arguments: Vec<_> = package.iter().map(|object| format!("{object:?}")).collect();
    arguments.join(", ")
}

pub(crate) fn locate(machine: &Machine<'_>, path: &str) -> Node {
    machine.find(Node::ROOT, path).unwrap()
}

pub(crate) fn exhaust(machine: &mut Machine<'_>) {
    let mut names = (0..0x1000).map(|number| format!("Z{number:03X}"));
    for size in [0x4000, 0x100, 0] {
        let bytes = vec![0; size];
        let failure = names.find_map(|name| {
            let outcome = machine.define(Node::ROOT, &name, &Object::Buffer(&bytes));
            outcome.err()
        });
        assert_eq!(failure, Some(Error::MemoryExhausted));
    }
    let node = locate(machine, "Z000");
    while machine.spawn(node, &[]).is_ok() {}
}

pub(crate) fn scorch(machine: &mut Machine<'_>) -> usize {
    let mut nodes = Vec::new();
    for size in [0x4000, 0x400, 0x40, 0] {
        let ashes = used_memory(size);
        loop {
            let name = format!("Z{:03X}", nodes.len());
            match machine.define(Node::ROOT, &name, &Object::Buffer(&ashes)) {
                Ok(node) => nodes.push(node),
                Err(error) => {
                    assert_eq!(error, Error::MemoryExhausted);
                    break;
                }
            }
        }
    }
    for node in nodes {
        machine.remove(node).unwrap();
    }
    machine.compact()
}

pub(crate) fn run_scorched(terms: &str, body: &str) -> String {
    let terms = format!("{terms} Method (MAIN) {{ {body} }}");
    let mut laboratory = Laboratory::from_source(&terms);
    laboratory.memory = used_memory(1 << 16);
    let (mut machine, host) = laboratory.boot();
    let task = machine.spawn(locate(&machine, "MAIN"), &[]).unwrap();
    while let Some(time) = machine.run(host) {
        scorch(&mut machine);
        host.idle(time);
    }
    describe(machine.outcome(task).map(Option::unwrap))
}

pub(crate) fn child_names(machine: &Machine<'_>, node: Node) -> Vec<Segment> {
    let children = machine.children(node);
    children.map(|child| machine.name(child).unwrap()).collect()
}

impl Laboratory {
    pub(crate) fn with_device(objects: &impl Term) -> Self {
        Self::new((
            name("SEEN", Package(())),
            device("DEV0", objects),
            device("DEV1", ()),
        ))
    }

    pub(crate) fn new(terms: impl Term) -> Self {
        Self::with_revision(2, terms)
    }

    pub(crate) fn with_revision(revision: u8, terms: impl Term) -> Self {
        Self::from_code(revision, &assemble(terms))
    }

    pub(crate) fn from_source(terms: &str) -> Self {
        Self::from_code(2, &compile(terms))
    }

    pub(crate) fn from_code(revision: u8, code: &[u8]) -> Self {
        Self {
            memory: used_memory(1 << 20),
            host: Simulator::default(),
            tables: vec![seal(*b"DSDT", revision, code)],
            limits: None,
        }
    }

    pub(crate) fn boot(&mut self) -> (Machine<'_>, &mut Simulator) {
        let mut machine = Machine::new(&mut self.memory).unwrap();
        if let Some(limits) = self.limits {
            machine.set_limits(limits);
        }
        for table in &self.tables {
            machine.load(&mut self.host, table).unwrap();
        }
        (machine, &mut self.host)
    }

    pub(crate) fn call(&mut self, path: &str, arguments: &[Object<'_>]) -> String {
        let (mut machine, host) = self.boot();
        describe(machine.call(host, Node::ROOT, path, arguments))
    }
}

pub(crate) fn describe(outcome: Result<Object<'_>>) -> String {
    match outcome {
        Ok(object) => format!("{object:?}"),
        Err(error) => format!("{error:?}"),
    }
}

pub(crate) fn run(body: &str) -> String {
    run_with("", body)
}

pub(crate) fn trace(terms: &str, body: &str) -> (String, Vec<String>) {
    let terms = format!("{terms} Method (MAIN) {{ {body} }}");
    let mut laboratory = Laboratory::from_source(&terms);
    laboratory.host.is_recording = true;
    let outcome = laboratory.call("MAIN", &[]);
    (outcome, laboratory.host.journal.split_off(1))
}

pub(crate) fn run_with(terms: &str, body: &str) -> String {
    let terms = format!("{terms} Method (MAIN) {{ {body} }}");
    Laboratory::from_source(&terms).call("MAIN", &[])
}

pub(crate) fn price_of(terms: &str, work: impl Fn(&mut Machine<'_>, &mut Simulator)) -> u64 {
    let table = seal(*b"DSDT", 2, &compile(terms));
    let mut memory = used_memory(1 << 20);
    let mut is_enough = |operations| {
        let mut host = Simulator::default();
        let mut machine = Machine::new(&mut memory).unwrap();
        machine.load(&mut host, &table).unwrap();
        host.faults.clear();
        machine.set_limits(Limits {
            operations,
            ..Limits::default()
        });
        work(&mut machine, &mut host);
        let mut errors = host.faults.iter().map(|fault| fault.error);
        !errors.any(|error| error == Error::OperationsExhausted)
    };
    let (mut low, mut high) = (0, 1 << 22);
    assert!(is_enough(high), "{terms}");
    while high - low > 1 {
        let middle = u64::midpoint(low, high);
        if is_enough(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

pub(crate) fn without_limits<Answer>(
    machine: &mut Machine<'_>,
    work: impl FnOnce(&mut Machine<'_>) -> Answer,
) -> Answer {
    let limits = machine.limits();
    machine.set_limits(Limits::default());
    let answer = work(machine);
    machine.set_limits(limits);
    answer
}

pub(crate) fn price_of_unloading(tables: &[Vec<u8>], chosen: usize) -> u64 {
    let terms = "Name (HAND, 0) Method (MAIN) {Unload (HAND)}";
    price_of(terms, |machine, host| {
        without_limits(machine, |machine| {
            let handles = tables
                .iter()
                .map(|table| machine.load(host, table).unwrap());
            let handles: Vec<_> = handles.collect();
            assert_eq!(machine.definitions().skip(1).collect::<Vec<_>>(), handles);
            machine.remove(locate(machine, "HAND")).unwrap();
            let handle = Object::Definition(handles[chosen]);
            machine.define(Node::ROOT, "HAND", &handle).unwrap();
        });
        let _ = machine.call(host, Node::ROOT, "MAIN", &[]);
    })
}

pub(crate) fn price(terms: &str) -> u64 {
    price_of(terms, |machine, host| {
        let _ = machine.call(host, Node::ROOT, "MAIN", &[]);
    })
}

pub(crate) fn climb(body: &str) -> u64 {
    let names: Vec<_> = (0..200).map(|level| format!("D{level:03}")).collect();
    let opening: String = names.iter().fold(String::new(), |opening, name| {
        opening + &format!("Device ({name}) {{")
    });
    price(&format!(
        "Name (ABCD, Buffer (1) {{5}}) {opening} Method (WORK) {{{body}}} {} Method (MAIN) {{\\{}.WORK ()}}",
        "}".repeat(names.len()),
        names.join(".")
    ))
}

pub(crate) fn evaluate(body: impl Term) -> String {
    Laboratory::new(method("MAIN", 0, body)).call("MAIN", &[])
}

#[test]
fn the_essentials_stand_at_the_front_door() {
    let source = block("Method (MAIN, 1) {Return (Arg0 * 2)}");
    let mut memory = used_memory(1 << 16);
    let program = Program::parse(&source, &(), &mut memory).unwrap();
    let table = write(&program);
    let mut memory = used_memory(1 << 16);
    let mut machine = Machine::new(&mut memory).unwrap();
    let mut host = Pendulum::default();
    machine.load(&mut host, &table).unwrap();
    let argument = [Object::Integer(21)];
    let answer = machine.call(&mut host, Node::ROOT, "MAIN", &argument);
    assert_eq!(answer, Ok(Object::Integer(42)));
}
