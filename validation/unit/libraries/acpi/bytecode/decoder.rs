// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the static decoder: exact event streams, and code rebuilt from its events.

use std::cell::RefCell;

use acpi::bytecode::assembly::{Buffer, Package};
use acpi::bytecode::decoder::{Decoder, Event, FRAME_SIZE, Resolver};
use acpi::bytecode::field::FieldEntry;
use acpi::bytecode::length::PackageLength;
use acpi::bytecode::operation::{Argument, Operation, Signature};
use acpi::bytecode::token::Token;
use acpi::foundation::error::Error;
use acpi::foundation::name::{Path, Segment};
use acpi::foundation::reader::Reader;

use crate::{Chaos, Laboratory, assemble, encode, give, invoke, method, name, path, store, unit};

struct Known(&'static str, u8);

impl Resolver for Known {
    fn parent(&self, object: u64) -> Option<u64> {
        (object == 1).then_some(Self::ROOT)
    }

    fn child(&self, object: u64, name: Segment) -> Option<u64> {
        (object == Self::ROOT && name.to_string() == self.0).then_some(1)
    }

    fn arguments(&self, object: u64) -> Option<u8> {
        (object == 1).then_some(self.1)
    }
}

fn describe(code: &[u8], resolver: &impl Resolver) -> Result<Vec<String>, Error> {
    let mut memory = [0; 16 * FRAME_SIZE];
    let mut decoder = Decoder::new(&Reader::new(code), &mut memory);
    let mut events = Vec::new();
    while let Some(event) = decoder.next(resolver)? {
        let indentation = "  ".repeat(decoder.depth());
        events.push(match event {
            Event::Begin(operation) => format!("{}{operation:?} {{", &indentation[2..]),
            Event::End(_) => format!("{indentation}}}"),
            Event::BeginCall { method, arguments } => {
                format!("{}{method}/{arguments} (", &indentation[2..])
            }
            Event::EndCall => format!("{indentation})"),
            Event::Token(token) => format!("{indentation}{token:?}"),
            Event::Field(entry) => format!("{indentation}{entry:?}"),
            Event::Bytes(bytes) => format!("{indentation}{bytes:?}"),
            Event::Omitted => format!("{indentation}-"),
        });
    }
    Ok(events)
}

#[test]
fn nothing_is_known_around_an_isolated_program() {
    assert_eq!(().parent(1), None);
    assert_eq!(().child(0, Segment::parse("ABCD").unwrap()), None);
    assert_eq!(().arguments(0), None);
}

#[test]
fn events_follow_the_structure() {
    let code = assemble((
        name("FOO", Package((1_u8, Buffer(&[7, 8])))),
        method(
            "BAR",
            1,
            (
                store(Token::Argument(0), "FOO"),
                give(invoke("BAR", (Operation::Add.of((1_u8, 2_u8)),))),
            ),
        ),
    ));
    let events = describe(&code, &Known("BAR", 1)).unwrap();
    let expected = "\
Name {
  Name(FOO)
  Package {
    Integer(2)
    Integer(1)
    Buffer {
      Integer(2)
      [7, 8]
    }
  }
}
Method {
  Name(BAR)
  Integer(1)
  Store {
    Argument(0)
    Name(FOO)
  }
  Return {
    BAR/1 (
      Add {
        Integer(1)
        Integer(2)
        -
      }
    )
  }
}";
    assert_eq!(events.join("\n"), expected);
}

#[test]
fn elements_of_packages_are_terms_or_names() {
    let sum = Operation::Add.of((invoke("BAR", (1_u8,)), 2_u8));
    let code = assemble(Package((path("BAR"), Token::Local(0), sum)));
    let expected = "\
Package {
  Integer(3)
  Name(BAR)
  Local(0)
  Add {
    BAR/1 (
      Integer(1)
    )
    Integer(2)
    -
  }
}";
    let events = describe(&code, &Known("BAR", 1));
    assert_eq!(events.map(|events| events.join("\n")), Ok(expected.into()));
}

#[test]
fn unknown_calls_become_names() {
    let code = assemble(give(invoke("BAR", (1_u8,))));
    assert_eq!(
        describe(&code, &()).unwrap(),
        ["Return {", "  Name(BAR)", "}", "Integer(1)"]
    );
}

#[test]
fn machines_resolve_calls() {
    let terms = || {
        Operation::Device.of((
            "\\_SB.DEV0",
            (
                method("ARGS", 2, give(1_u8)),
                method(
                    "MAIN",
                    0,
                    (
                        give(invoke("ARGS", (1_u8, 2_u8))),
                        store(Token::Debug, "MAIN"),
                    ),
                ),
            ),
        ))
    };
    let mut laboratory = Laboratory::new(terms());
    let (machine, _) = laboratory.boot();
    let events = describe(&assemble(terms()), &machine).unwrap();
    assert!(
        events.iter().any(|event| event.trim() == "ARGS/2 ("),
        "{events:?}"
    );
    assert!(
        events.iter().any(|event| event.trim() == "MAIN/0 ("),
        "{events:?}"
    );
}

struct Scopes(RefCell<Vec<String>>);

impl Resolver for Scopes {
    fn parent(&self, _: u64) -> Option<u64> {
        unreachable!()
    }

    fn child(&self, _: u64, _: Segment) -> Option<u64> {
        unreachable!()
    }

    fn arguments(&self, _: u64) -> Option<u8> {
        unreachable!()
    }

    fn locate(&self, scope: u64, path: &Path<'_>) -> Option<u64> {
        let mut scopes = self.0.borrow_mut();
        let outer = scopes[usize::try_from(scope).unwrap()].clone();
        if path.to_string() == "HERE" {
            scopes.push(format!("{path} in {outer}"));
            return None;
        }
        scopes.push(format!("{outer}/{path}"));
        u64::try_from(scopes.len() - 1).ok()
    }
}

struct Nested;

impl Resolver for Nested {
    fn parent(&self, object: u64) -> Option<u64> {
        object.checked_sub(1)
    }

    fn child(&self, object: u64, name: Segment) -> Option<u64> {
        match (object, &name.bytes()) {
            (0 | 3, b"LOW_") => Some(object + 10),
            (0..=4, b"NEXT") => Some(object + 1),
            _ => None,
        }
    }

    fn arguments(&self, object: u64) -> Option<u8> {
        u8::try_from(object).ok()
    }
}

#[test]
fn names_are_searched_by_the_rules_of_the_namespace() {
    for (scope, name, expected) in [
        (0, "LOW", Some(10)),
        (2, "LOW", Some(10)),
        (3, "LOW", Some(13)),
        (5, "LOW", Some(13)),
        (5, "^^LOW", Some(13)),
        (5, "^LOW", None),
        (5, "\\LOW", Some(10)),
        (5, "\\NEXT.NEXT.NEXT.LOW", Some(13)),
        (2, "NEXT.LOW", Some(13)),
        (1, "NEXT.LOW", None),
        (4, "^^^^", Some(0)),
        (4, "^^^^^", None),
        (4, "\\", Some(0)),
        (4, "NONE", None),
    ] {
        let path = path(name);
        assert_eq!(Nested.locate(scope, &path), expected, "{path}");
        assert_eq!(
            Nested.count(scope, &path).map(u64::from),
            expected,
            "{path}"
        );
    }
}

struct Endless;

impl Resolver for Endless {
    fn parent(&self, object: u64) -> Option<u64> {
        Some(object + 1)
    }

    fn child(&self, object: u64, name: Segment) -> Option<u64> {
        let name = name.to_string();
        (name == format!("X{object}")).then_some(object)
    }

    fn arguments(&self, _: u64) -> Option<u8> {
        None
    }
}

#[test]
fn scopes_without_an_end_are_left_in_time() {
    for (scope, name, expected) in [
        (0, "X255", Some(255)),
        (0, "X256", None),
        (7, "X262", Some(262)),
        (7, "X263", None),
        (7, "^X8", Some(8)),
        (7, "^X9", None),
        (0, "NONE", None),
    ] {
        assert_eq!(Endless.locate(scope, &path(name)), expected, "{name}");
    }
    for (ascent, expected) in [(255, Some(255)), (256, None), (100_000, None)] {
        let name = "^".repeat(ascent);
        assert_eq!(Endless.locate(0, &path(&name)), expected, "{ascent}");
    }
}

#[test]
fn every_name_is_resolved_in_its_scope() {
    let here = path("HERE");
    let code = assemble((
        here,
        Operation::Scope.of((
            "\\_SB",
            (
                Operation::Device.of(("DEV0", (method("MAIN", 0, give(here)), here))),
                Operation::If.of((here, Operation::ThermalZone.of(("ZONE", ())))),
            ),
        )),
        Operation::PowerResource.of(("POWR", 0_u8, 0_u16, here)),
        Operation::Processor.of(("CPU0", 0_u8, 0_u32, 0_u8, here)),
        Operation::OperationRegion.of(("REGI", 0_u8, here, 1_u8)),
    ));
    let scopes = Scopes(RefCell::new(vec![String::new()]));
    let mut memory = [0; 8 * FRAME_SIZE];
    let mut decoder = Decoder::new(&Reader::new(&code), &mut memory);
    while decoder.next(&scopes).unwrap().is_some() {}
    let expected = [
        "",
        "HERE in ",
        "/\\_SB",
        "/\\_SB/DEV0",
        "/\\_SB/DEV0/MAIN",
        "HERE in /\\_SB/DEV0/MAIN",
        "HERE in /\\_SB/DEV0",
        "HERE in /\\_SB",
        "/\\_SB/ZONE",
        "/POWR",
        "HERE in /POWR",
        "/CPU0",
        "HERE in /CPU0",
        "HERE in ",
    ];
    assert_eq!(scopes.0.into_inner(), expected);
}

#[test]
fn bodies_can_be_skipped() {
    let code = assemble((method("MAIN", 0, ()), name("NUMB", 1_u8)));
    let mut poisoned = assemble(method("EVIL", 0, ()));
    poisoned[1] += 2;
    poisoned.extend([0x02, 0x03]);
    poisoned.extend(&code);
    let mut memory = [0; 4 * FRAME_SIZE];
    let mut decoder = Decoder::new(&Reader::at(&poisoned, 36), &mut memory);
    let mut methods = 0;
    let mut last = None;
    while let Some(event) = decoder.next(&()).unwrap() {
        if event == Event::Begin(Operation::Method) {
            methods += 1;
            decoder.skip();
        }
        last = Some(event);
    }
    assert_eq!((methods, last), (2, Some(Event::End(Operation::Name))));
    assert_eq!(decoder.position(), 36 + poisoned.len());
}

#[test]
fn nesting_needs_frames() {
    let mut code = vec![0x83; 100];
    code.push(0x60);
    let mut memory = [0; 100 * FRAME_SIZE];
    let run = |memory: &mut [u8]| {
        let mut decoder = Decoder::new(&Reader::new(&code), memory);
        let mut count = 0;
        loop {
            match decoder.next(&()) {
                Ok(Some(_)) => count += 1,
                Ok(None) => return Ok(count),
                Err(error) => return Err(error),
            }
        }
    };
    assert_eq!(run(&mut memory), Ok(201));
    let shortened = &mut memory[..100 * FRAME_SIZE - 1];
    assert_eq!(run(shortened), Err(Error::InsufficientSpace));
    assert_eq!(run(&mut []), Err(Error::InsufficientSpace));
}

#[test]
fn errors_name_their_position() {
    let decode = |code: &[u8]| describe(code, &()).unwrap_err();
    assert_eq!(decode(&[0xA4]), Error::UnexpectedEnd { position: 1 });
    assert_eq!(
        decode(&[0xA3, 0x02]),
        Error::InvalidStructure { position: 1 }
    );
    assert_eq!(
        decode(&[0xA4, 0xA5]),
        Error::InvalidStructure { position: 1 }
    );
    assert_eq!(
        decode(&[0xA0, 0x05, 1]),
        Error::UnexpectedEnd { position: 1 }
    );
    assert_eq!(
        decode(&[0x70, 1, 0x0A]),
        Error::UnexpectedEnd { position: 3 }
    );
}

fn rebuild(code: &[u8]) -> Result<Vec<u8>, Error> {
    let mut memory = [0; 256 * FRAME_SIZE];
    let mut decoder = Decoder::new(&Reader::new(code), &mut memory);
    let mut rebuilt = Vec::new();
    let mut starts: Vec<(usize, Signature)> = vec![(0, Signature::new(&[Argument::Terms]))];
    while let Some(event) = decoder.next(&())? {
        let place = starts.last_mut().map(|(_, signature)| {
            let place = signature.first();
            let is_list = matches!(
                place,
                Some(Argument::Terms | Argument::Elements | Argument::Fields)
            );
            if !is_list && !matches!(event, Event::End(_)) {
                *signature = signature.rest();
            }
            place
        });
        match event {
            Event::Begin(operation) => {
                rebuilt.extend(encode(&Token::Operation(operation)));
                starts.push((rebuilt.len(), operation.signature()));
            }
            Event::End(operation) => {
                let (start, _) = starts.pop().unwrap();
                if operation.is_enclosed() {
                    let length = PackageLength::enclosing(rebuilt.len() - start).unwrap();
                    rebuilt.splice(start..start, encode(&length));
                }
            }
            Event::Token(Token::Integer(value)) => match place.flatten() {
                Some(Argument::Byte) => rebuilt.push(value.try_into().unwrap()),
                Some(Argument::Word) => rebuilt.extend(u16::try_from(value).unwrap().to_le_bytes()),
                Some(Argument::DoubleWord) => {
                    rebuilt.extend(u32::try_from(value).unwrap().to_le_bytes());
                }
                _ => rebuilt.extend(encode(&Token::Integer(value))),
            },
            Event::Token(token) => rebuilt.extend(encode(&token)),
            Event::Field(entry) => rebuilt.extend(encode(&entry)),
            Event::Bytes(bytes) => rebuilt.extend(bytes),
            Event::Omitted => rebuilt.push(0),
            Event::BeginCall { .. } | Event::EndCall => unreachable!(),
        }
    }
    Ok(rebuilt)
}

#[test]
fn decoded_code_can_be_rebuilt_exactly() {
    for seed in 0..3000 {
        let code = Chaos::new(seed).code(80);
        assert_eq!(rebuild(&code).as_ref(), Ok(&code), "seed {seed}");
    }
}

#[test]
fn noise_always_ends() {
    for seed in 0..20_000 {
        let mut chaos = Chaos::new(seed);
        let length = chaos.randomness.below(300);
        let code: Vec<_> = (0..length).map(|_| chaos.randomness.byte()).collect();
        let mut memory = [0; 32 * FRAME_SIZE];
        let mut decoder = Decoder::new(&Reader::new(&code), &mut memory);
        let mut count = 0;
        while let Ok(Some(_)) = decoder.next(&Known("AAAA", 7)) {
            count += 1;
        }
        assert!(count <= length * 3 + 1);
    }
}

#[test]
fn field_lists_are_decoded() {
    let code = assemble(Operation::Field.of((
        "REGI",
        1_u8,
        (FieldEntry::Gap { bits: 4 }, unit("FLD0", 4)),
    )));
    let events = describe(&code, &()).unwrap();
    assert_eq!(
        events[3..5],
        ["  Gap { bits: 4 }", "  Unit { name: FLD0, bits: 4 }"]
    );
}
