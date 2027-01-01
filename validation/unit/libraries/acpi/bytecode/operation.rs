// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the operation catalogue: unique encodings, consistent signatures and places.

use acpi::bytecode::operation::{Argument, Operation, Signature};

const ENCODINGS: [(Operation, u16); 88] = [
    (Operation::Alias, 0x06),
    (Operation::Name, 0x08),
    (Operation::Scope, 0x10),
    (Operation::Buffer, 0x11),
    (Operation::Package, 0x12),
    (Operation::VariablePackage, 0x13),
    (Operation::Method, 0x14),
    (Operation::External, 0x15),
    (Operation::Store, 0x70),
    (Operation::ReferenceOf, 0x71),
    (Operation::Add, 0x72),
    (Operation::Concatenate, 0x73),
    (Operation::Subtract, 0x74),
    (Operation::Increment, 0x75),
    (Operation::Decrement, 0x76),
    (Operation::Multiply, 0x77),
    (Operation::Divide, 0x78),
    (Operation::ShiftLeft, 0x79),
    (Operation::ShiftRight, 0x7A),
    (Operation::And, 0x7B),
    (Operation::NotAnd, 0x7C),
    (Operation::Or, 0x7D),
    (Operation::NotOr, 0x7E),
    (Operation::ExclusiveOr, 0x7F),
    (Operation::Not, 0x80),
    (Operation::FindSetLeftBit, 0x81),
    (Operation::FindSetRightBit, 0x82),
    (Operation::Dereference, 0x83),
    (Operation::ConcatenateResources, 0x84),
    (Operation::Modulo, 0x85),
    (Operation::Notify, 0x86),
    (Operation::SizeOf, 0x87),
    (Operation::Index, 0x88),
    (Operation::Match, 0x89),
    (Operation::CreateDoubleWordField, 0x8A),
    (Operation::CreateWordField, 0x8B),
    (Operation::CreateByteField, 0x8C),
    (Operation::CreateBitField, 0x8D),
    (Operation::ObjectType, 0x8E),
    (Operation::CreateQuadWordField, 0x8F),
    (Operation::LogicalAnd, 0x90),
    (Operation::LogicalOr, 0x91),
    (Operation::LogicalNot, 0x92),
    (Operation::LogicalEqual, 0x93),
    (Operation::LogicalGreater, 0x94),
    (Operation::LogicalLess, 0x95),
    (Operation::ToBuffer, 0x96),
    (Operation::ToDecimalString, 0x97),
    (Operation::ToHexadecimalString, 0x98),
    (Operation::ToInteger, 0x99),
    (Operation::ToString, 0x9C),
    (Operation::CopyObject, 0x9D),
    (Operation::Middle, 0x9E),
    (Operation::Continue, 0x9F),
    (Operation::If, 0xA0),
    (Operation::Else, 0xA1),
    (Operation::While, 0xA2),
    (Operation::NoOperation, 0xA3),
    (Operation::Return, 0xA4),
    (Operation::Break, 0xA5),
    (Operation::BreakPoint, 0xCC),
    (Operation::Mutex, 0x5B01),
    (Operation::Event, 0x5B02),
    (Operation::ConditionalReferenceOf, 0x5B12),
    (Operation::CreateField, 0x5B13),
    (Operation::LoadTable, 0x5B1F),
    (Operation::Load, 0x5B20),
    (Operation::Stall, 0x5B21),
    (Operation::Sleep, 0x5B22),
    (Operation::Acquire, 0x5B23),
    (Operation::Signal, 0x5B24),
    (Operation::Wait, 0x5B25),
    (Operation::Reset, 0x5B26),
    (Operation::Release, 0x5B27),
    (Operation::FromBinaryCodedDecimal, 0x5B28),
    (Operation::ToBinaryCodedDecimal, 0x5B29),
    (Operation::Unload, 0x5B2A),
    (Operation::Fatal, 0x5B32),
    (Operation::Timer, 0x5B33),
    (Operation::OperationRegion, 0x5B80),
    (Operation::Field, 0x5B81),
    (Operation::Device, 0x5B82),
    (Operation::Processor, 0x5B83),
    (Operation::PowerResource, 0x5B84),
    (Operation::ThermalZone, 0x5B85),
    (Operation::IndexField, 0x5B86),
    (Operation::BankField, 0x5B87),
    (Operation::DataTableRegion, 0x5B88),
];

fn is_list(argument: Argument) -> bool {
    matches!(
        argument,
        Argument::Terms | Argument::Elements | Argument::Fields | Argument::Bytes
    )
}

#[test]
fn every_operation_has_its_encoding() {
    for (operation, encoding) in ENCODINGS {
        assert_eq!(operation.encoding(), encoding, "{operation:?}");
        assert_eq!(Operation::from_encoding(encoding), Some(operation));
    }
    let known = (0..=u16::MAX).filter_map(Operation::from_encoding).count();
    assert_eq!(known, ENCODINGS.len());
    assert_eq!(Operation::ALL.len(), ENCODINGS.len());
}

#[test]
fn lists_end_exactly_the_enclosed_operations() {
    for operation in Operation::ALL {
        let arguments: Vec<_> = operation.signature().arguments().collect();
        let lists = arguments
            .iter()
            .filter(|argument| is_list(**argument))
            .count();
        assert_eq!(lists, usize::from(operation.is_enclosed()), "{operation:?}");
        assert_eq!(
            arguments.last().is_some_and(|last| is_list(*last)),
            operation.is_enclosed()
        );
    }
}

#[test]
fn signatures_pack_their_arguments_in_order() {
    let arguments = [
        Argument::Name,
        Argument::Byte,
        Argument::Term,
        Argument::Terms,
    ];
    let signature = Signature::new(&arguments);
    assert_eq!(signature.arguments().collect::<Vec<_>>(), arguments);
    assert_eq!(signature.first(), Some(Argument::Name));
    assert_eq!(signature.rest().first(), Some(Argument::Byte));
    assert_eq!(Signature::from_bits(signature.bits()), signature);
    assert_eq!(Signature::default().first(), None);
    for count in 0..=7 {
        let arguments: Vec<_> = Signature::of_method(count).arguments().collect();
        assert_eq!(arguments, vec![Argument::Term; count.into()]);
    }
    assert_eq!(Signature::of_method(u8::MAX), Signature::of_method(7));
}

#[test]
fn operations_fit_only_where_the_grammar_allows() {
    assert!(
        Operation::ALL
            .iter()
            .all(|operation| operation.fits(Argument::Terms))
    );
    assert!(Operation::Add.fits(Argument::Term));
    assert!(!Operation::While.fits(Argument::Term));
    assert!(Operation::Index.fits(Argument::Target));
    assert!(!Operation::Add.fits(Argument::Target));
    assert!(Operation::Buffer.fits(Argument::Elements));
    assert!(Operation::Store.fits(Argument::Elements));
    assert!(!Operation::While.fits(Argument::Elements));
    assert!(!Operation::Buffer.fits(Argument::Name));
}
