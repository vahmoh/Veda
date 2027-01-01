// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the assembler against machine code written by hand from the specification.

use acpi::bytecode::assembly::{Buffer, Invocation, Package, Term};
use acpi::bytecode::attribute::MatchOperator;
use acpi::bytecode::operation::{Argument, Operation};
use acpi::bytecode::token::Token::{self, Local};
use acpi::foundation::address::AddressSpace;
use acpi::foundation::error::Error;
use acpi::foundation::identifier::{CompressedIdentifier, UniversallyUniqueIdentifier};
use acpi::foundation::name::Segment;
use acpi::foundation::writer::Writer;

use crate::{assemble, give, method, name, path, store, unit};

fn refuse(term: impl Term) -> Error {
    term.assemble(Argument::Terms, &mut Writer::measuring())
        .unwrap_err()
}

#[test]
fn statements_have_the_specified_bytes() {
    assert_eq!(assemble(name("FOO", 0x1234_u16)), b"\x08FOO_\x0B\x34\x12");
    assert_eq!(assemble(store(Local(0), "FOO")), b"\x70\x60FOO_");
    assert_eq!(assemble(give("text")), b"\xA4\x0Dtext\0");
    assert_eq!(assemble(give(true)), [0xA4, 0xFF]);
    assert_eq!(assemble(give(false)), [0xA4, 0x00]);
    assert_eq!(assemble(give(Token::Revision)), [0xA4, 0x5B, 0x30]);
    assert_eq!(
        assemble(Operation::Device.of(("DEV", ()))),
        b"\x5B\x82\x05DEV_"
    );
    assert_eq!(
        assemble(method("M", 2, give(1_u8))),
        b"\x14\x08M___\x02\xA4\x01"
    );
    assert_eq!(
        assemble(Operation::If.of((Local(0), Operation::Break.of(())))),
        [0xA0, 3, 0x60, 0xA5]
    );
    let region = Operation::OperationRegion.of(("R", AddressSpace::SystemPort, 0x80_u8, 4_u8));
    assert_eq!(assemble(region), b"\x5B\x80R___\x01\x0A\x80\x0A\x04");
    assert_eq!(
        assemble(Operation::Acquire.of(("M", 0xFFFF_u16))),
        b"\x5B\x23M___\xFF\xFF"
    );
    assert_eq!(
        assemble(Operation::Fatal.of((1_u8, 2_u8, 3_u8))),
        [0x5B, 0x32, 1, 2, 0, 0, 0, 0x0A, 3]
    );
}

#[test]
fn omitted_operands_become_null() {
    assert_eq!(
        assemble(Operation::Add.of((Local(0), 1_u8))),
        [0x72, 0x60, 1, 0]
    );
    assert_eq!(
        assemble(Operation::Divide.of((Local(0), 1_u8, (), Local(1)))),
        [0x78, 0x60, 1, 0, 0x61]
    );
    assert_eq!(
        assemble(Operation::Divide.of((Local(0), 1_u8, None::<u8>))),
        [0x78, 0x60, 1, 0, 0]
    );
    assert_eq!(assemble(Operation::While.of((1_u8,))), [0xA2, 2, 1]);
    assert_eq!(assemble(Operation::Else.of(())), [0xA1, 1]);
    assert_eq!(
        assemble(Operation::Add.of((Local(0), 1_u8, 0_u8))),
        [0x72, 0x60, 1, 0]
    );
    assert_eq!(
        refuse(Operation::Add.of((Local(0),))),
        Error::InvalidInstruction
    );
    assert_eq!(
        refuse(Operation::Store.of((Local(0),))),
        Error::InvalidInstruction
    );
}

#[test]
fn aggregates_count_their_elements() {
    let package = Package((1_u8, "a", path("\\B"), Buffer(&[7]), Package(())));
    assert_eq!(
        assemble(name("P", package)),
        b"\x08P___\x12\x12\x05\x01\x0Da\0\\B___\x11\x03\x01\x07\x12\x02\x00"
    );
    let large = [0_u8; 256];
    assert_eq!(
        assemble(Package(large.as_slice()))[..7],
        [0x13, 0x45, 0x10, 0x0B, 0x00, 0x01, 0]
    );
    let nested = Package(((1_u8, 2_u8), [3_u8, 4], Some(5_u8), None::<u8>));
    assert_eq!(
        assemble(nested),
        [0x12, 11, 5, 1, 0x0A, 2, 0x0A, 3, 0x0A, 4, 0x0A, 5]
    );
    assert_eq!(assemble(Buffer(&[0; 3])), [0x11, 6, 0x0A, 3, 0, 0, 0]);
    let sized = Operation::Buffer.of((10_u8, [1_u8, 2]));
    assert_eq!(assemble(sized), [0x11, 5, 0x0A, 10, 1, 2]);
}

#[test]
fn identifiers_become_their_encoded_values() {
    let bridge = CompressedIdentifier::parse("PNP0A03").unwrap();
    assert_eq!(
        assemble(name("_HID", bridge)),
        b"\x08_HID\x0C\x41\xD0\x0A\x03"
    );
    let unique =
        UniversallyUniqueIdentifier::parse("33db4d5b-1ff7-401c-9657-7441c03dd766").unwrap();
    let bytes = [
        0x5B, 0x4D, 0xDB, 0x33, 0xF7, 0x1F, 0x1C, 0x40, 0x96, 0x57, 0x74, 0x41, 0xC0, 0x3D, 0xD7,
        0x66,
    ];
    assert_eq!(assemble(unique)[4..], bytes);
}

#[test]
fn calls_carry_their_arguments() {
    let call = Invocation {
        method: path("\\A.B"),
        arguments: (1_u8, "x"),
    };
    assert_eq!(assemble(give(call)), b"\xA4\\\x2EA___B___\x01\x0Dx\0");
    assert_eq!(assemble(call), b"\\\x2EA___B___\x01\x0Dx\0");
    assert_eq!(refuse(Package((call,))), Error::InvalidInstruction);
}

#[test]
fn elements_may_be_computed() {
    let package = Package((
        Local(0),
        Token::Argument(1),
        Token::Revision,
        Token::Debug,
        Operation::Add.of((1_u8, Local(0))),
    ));
    assert_eq!(
        assemble(package),
        [
            0x12, 12, 5, 0x60, 0x69, 0x5B, 0x30, 0x5B, 0x31, 0x72, 1, 0x60, 0
        ]
    );
    let statement = Package((Operation::Sleep.of((1_u8,)),));
    assert_eq!(refuse(statement), Error::InvalidInstruction);
}

#[test]
fn terms_are_checked_against_their_place() {
    assert_eq!(
        refuse(give(Operation::Break.of(()))),
        Error::InvalidInstruction
    );
    assert_eq!(refuse(name("lower", 1_u8)), Error::InvalidText);
    assert_eq!(
        refuse(store(1_u8, Operation::Add.of((1_u8, 2_u8)))),
        Error::InvalidInstruction
    );
    assert_eq!(refuse(store(1_u8, 5_u8)), Error::InvalidInstruction);
    assert_eq!(
        refuse(Operation::Add.of((1_u8, 2_u8, 5_u8))),
        Error::InvalidInstruction
    );
    assert_eq!(
        refuse(store(1_u8, Token::Revision)),
        Error::InvalidInstruction
    );
    assert_eq!(
        refuse(Operation::Mutex.of(("M", 0x100_u16))),
        Error::ValueOutOfRange
    );
    assert_eq!(
        refuse(Operation::Mutex.of(("M", "text"))),
        Error::InvalidInstruction
    );
    assert_eq!(
        refuse(give(AddressSpace::SystemPort)),
        Error::InvalidInstruction
    );
    assert_eq!(refuse("text"), Error::InvalidInstruction);
    assert_eq!(refuse(give((1_u8, 2_u8))), Error::InvalidInstruction);
    assert_eq!(refuse(give([1_u8, 2])), Error::InvalidInstruction);
    assert_eq!(refuse(give(())), Error::InvalidInstruction);
    assert_eq!(refuse(give(unit("FLD0", 8))), Error::InvalidInstruction);
    assert_eq!(refuse(store(1_u8, Buffer(&[]))), Error::InvalidInstruction);
    assert_eq!(
        refuse(Operation::Mutex.of(("M", path("M")))),
        Error::InvalidInstruction
    );
    for token in [Local(0), Token::Argument(0), Token::Debug] {
        assert_eq!(
            refuse(Operation::Name.of((token, 1_u8))),
            Error::InvalidInstruction
        );
        let mutex = Operation::Mutex.of(("M", token));
        assert_eq!(refuse(mutex), Error::InvalidInstruction);
    }
}

#[test]
fn operators_and_segments_are_terms() {
    let search = Operation::Match.of((
        Segment::parse("PKG").unwrap(),
        MatchOperator::Equal,
        5_u8,
        MatchOperator::Always,
        0_u8,
        0_u8,
    ));
    assert_eq!(
        assemble(give(search)),
        b"\xA4\x89PKG_\x01\x0A\x05\x00\x00\x00"
    );
    let same = Operation::LogicalNot.of((Operation::LogicalEqual.of((Local(1), 0_u8)),));
    assert_eq!(assemble(give(same)), [0xA4, 0x92, 0x93, 0x61, 0]);
}

#[test]
fn tokens_are_terms() {
    assert_eq!(assemble(give(Token::Integer(5))), [0xA4, 0x0A, 5]);
    assert_eq!(assemble(give(Token::String("a".into()))), b"\xA4\x0Da\0");
    assert_eq!(assemble(give(Token::Name(path("ABCD")))), b"\xA4ABCD");
    assert_eq!(assemble(store(1_u8, Token::Debug)), [0x70, 1, 0x5B, 0x31]);
    let operation = Token::Operation(Operation::Break);
    assert_eq!(refuse(operation), Error::InvalidInstruction);
}
