// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of field lists: units, gaps, offsets, access changes and connections, bit by bit.

use acpi::bytecode::attribute::{AccessAttribute, AccessType, UpdateRule};
use acpi::bytecode::field::FieldEntry;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::foundation::address::AddressSpace;
use acpi::resource::descriptor::Descriptor;
use acpi::resource::pin::PinConnection;
use acpi::resource::template::Template;

use crate::{
    assert_canonical, block, encode, flags, path, problems, translate, translations, unit,
};

const fn access(kind: AccessType, attribute: AccessAttribute, length: u8) -> FieldEntry<'static> {
    FieldEntry::Access {
        kind,
        attribute,
        length,
    }
}

const fn gap(bits: u32) -> FieldEntry<'static> {
    FieldEntry::Gap { bits }
}

#[test]
fn units_follow_each_other() {
    let normal = flags(AccessType::Any, false, UpdateRule::Preserve);
    let locked = flags(AccessType::Byte, true, UpdateRule::WriteAsOnes);
    let region = path("REG0");
    translations! {
        "Field (REG0) {}" => Operation::Field.of((region, normal, ())),
        "Field (REG0, AnyAcc, NoLock, Preserve) {AAAA, 1, BBBB, 7}" => {
            Operation::Field.of((region, normal, (unit("AAAA", 1), unit("BBBB", 7))))
        },
        "Field (REG0, ByteAcc, Lock, WriteAsOnes) {A, 1, , 7, B, 0x3F, , 0x40, C, 0xFFF,}" => {
            let units = (unit("A", 1), gap(7), unit("B", 0x3F), gap(0x40), unit("C", 0xFFF));
            Operation::Field.of((region, locked, units))
        },
        "Field (REG0) {A, 1, Offset (0x2000000), B, 0xFFFFFFF, , 0xFFFFFFF}" => {
            let longest = 0x0FFF_FFFF;
            let units = (unit("A", 1), gap(longest), unit("B", longest), gap(longest));
            Operation::Field.of((region, normal, units))
        },
        "Field (REG0) {A, 1, Offset (0x4000000), , 0x10000000, B, 8, , 0}" => {
            let longest = gap(0x0FFF_FFFF);
            let gaps = (longest, longest, gap(1), longest, gap(1));
            Operation::Field.of((region, normal, (unit("A", 1), gaps, unit("B", 8), gap(0))))
        },
        "Field (REG0) {Offset (0x1FFFFFFF), A, 7}" => {
            let four = || [gap(0x0FFF_FFFF); 4];
            let gaps = (four(), four(), four(), four(), gap(8));
            Operation::Field.of((region, normal, (gaps, unit("A", 7))))
        },
        "Field (REG0) {Offset (0x1FFFFFFF), , 7}" => {
            let four = || [gap(0x0FFF_FFFF); 4];
            let gaps = (four(), four(), four(), four(), gap(8), gap(7));
            Operation::Field.of((region, normal, gaps))
        },
        "Field (REG0) {Offset (0), A, 8, Offset (4), B, 4, Offset (5), C, 1, Offset (0x100)}" => {
            let units = (unit("A", 8), gap(24), unit("B", 4), gap(4), unit("C", 1), gap(2007));
            Operation::Field.of((region, normal, units))
        },
        "IndexField (IDX0, DAT0, ByteAcc, Lock, WriteAsOnes) {Offset (0x10), A, 8}" => {
            let names = (path("IDX0"), path("DAT0"));
            Operation::IndexField.of((names.0, names.1, locked, (gap(128), unit("A", 8))))
        },
        "BankField (REG0, BNK0, Local0 + 1, ByteAcc, Lock, WriteAsOnes) {A, 8}" => {
            let bank = Operation::Add.of((Token::Local(0), 1_u8, ()));
            Operation::BankField.of((region, path("BNK0"), bank, locked, (unit("A", 8),)))
        },
    }
}

#[test]
fn access_can_change_between_units() {
    let buffered = flags(AccessType::Buffer, false, UpdateRule::Preserve);
    let normal = AccessAttribute::Normal;
    translations! {
        "Field (REG0, BufferAcc) {AccessAs (BufferAcc, AttribByte), A, 8}" => {
            let units = (access(AccessType::Buffer, AccessAttribute::Byte, 0), unit("A", 8));
            Operation::Field.of((path("REG0"), buffered, units))
        },
        "Field (REG0, BufferAcc) {AccessAs (ByteAcc), AccessAs (WordAcc,), AccessAs (DWordAcc, 0)}" => {
            let units = (
                access(AccessType::Byte, normal, 0),
                access(AccessType::Word, normal, 0),
                access(AccessType::DoubleWord, normal, 0),
            );
            Operation::Field.of((path("REG0"), buffered, units))
        },
        "Field (REG0, BufferAcc) {AccessAs (BufferAcc, AttribRawBytes (0x20)), A, 8}" => {
            let units = (access(AccessType::Buffer, AccessAttribute::RawBytes, 0x20), unit("A", 8));
            Operation::Field.of((path("REG0"), buffered, units))
        },
        "Field (REG0, BufferAcc) {AccessAs (BufferAcc, SMBQuick), A, 8}" => {
            let units = (access(AccessType::Buffer, AccessAttribute::Quick, 0), unit("A", 8));
            Operation::Field.of((path("REG0"), buffered, units))
        },
    }
}

#[test]
fn connections_name_their_resource_or_contain_it() {
    let bytes = flags(AccessType::Byte, false, UpdateRule::Preserve);
    let pins = [3_u16];
    let connection = Descriptor::PinConnection(PinConnection {
        usage: acpi::resource::pin::PinUsage {
            mode: acpi::resource::pin::PinMode::InputOutput {
                restriction: acpi::resource::pin::PinRestriction::OutputOnly,
                is_shared: false,
            },
            is_consumer: true,
        },
        pins: pins[..].into(),
        source: acpi::resource::source::Source {
            index: 0,
            path: Some("\\_SB.GPI0".into()),
        },
        ..PinConnection::default()
    });
    let descriptor = encode(&Template::new(&[connection]));
    let entry = FieldEntry::Descriptor(&descriptor);
    translations! {
        "Field (REG0, ByteAcc) {Connection (\\_SB.RES0), A, 1}" => {
            let units = (FieldEntry::Connection(path("\\_SB.RES0")), unit("A", 1));
            Operation::Field.of((path("REG0"), bytes, units))
        },
        "Field (REG0, ByteAcc) {
            Connection (GpioIO (Exclusive, PullDefault, , , IoRestrictionOutputOnly,
                \"\\\\_SB.GPI0\") {3}),
            A, 1
        }" => Operation::Field.of((path("REG0"), bytes, (entry, unit("A", 1)))),
        "Field (REG0, ByteAcc) {Connection (RawDataBuffer () {1, 2, 3}), A, 1}" => {
            let units = (FieldEntry::Descriptor(&[1, 2, 3]), unit("A", 1));
            Operation::Field.of((path("REG0"), bytes, units))
        },
    }
}

#[test]
fn regions_describe_where_fields_live() {
    translations! {
        "OperationRegion (REG0, SystemIO, 0x70, 2)" => {
            Operation::OperationRegion.of((path("REG0"), AddressSpace::SystemPort, 0x70_u8, 2_u8))
        },
        "OperationRegion (REG0, 0x80, Local0, 2)" => {
            Operation::OperationRegion.of((path("REG0"), 0x80_u8, Token::Local(0), 2_u8))
        },
        "DataTableRegion (REG0, \"OEM1\", \"\", \"\")" => {
            Operation::DataTableRegion.of((path("REG0"), "OEM1", "", ""))
        },
        "CreateField (Local0, 3, 5, FLD0)" => {
            Operation::CreateField.of((Token::Local(0), 3_u8, 5_u8, path("FLD0")))
        },
        "CreateDWordField (Local0, 3, FLD0)" => {
            Operation::CreateDoubleWordField.of((Token::Local(0), 3_u8, path("FLD0")))
        },
    }
}

#[test]
fn impossible_layouts_are_refused() {
    problems! {
        "Field (REG0) {A, 8, Offset (0)}" => BackwardOffset,
        "Field (REG0) {A, 9, Offset (1)}" => BackwardOffset,
        "Field (REG0) {A, 0x10000000}" => ValueOutOfRange,
        "Field (REG0) {, 0x100000000}" => ValueOutOfRange,
        "Field (REG0) {, 0xFFFFFFFF, , 1}" => ValueOutOfRange,
        "Field (REG0) {Offset (0x1FFFFFFF), , 8}" => ValueOutOfRange,
        "Field (REG0) {Offset (0x20000000)}" => ValueOutOfRange,
        "Field (REG0) {Offset (0x2000000000000001)}" => ValueOutOfRange,
        "Field (REG0) {AccessAs (16)}" => ValueOutOfRange,
        "Field (REG0) {Offset (0xFFFFFFFFFFFFFFFF)}" => ValueOutOfRange,
        "Field (REG0) {A, Local0}" => Expected("a number"),
        "Field (REG0) {A B}" => Expected(","),
        "Field (REG0) {A, 1 B, 1}" => Expected(","),
        "Field (REG0) {TOOLONG, 1}" => InvalidName,
        "Field (REG0) {Ones, 1}" => InvalidName,
        "Field (REG0) {A, \"text\"}" => Expected("a number"),
        "Field (REG0) {1, 1}" => Expected("a field"),
        "Field (REG0) {Access (ByteAcc)}" => MisplacedTerm,
        "Field (REG0) {Connection (Local0)}" => MisplacedTerm,
        "Field (REG0) {Connection ()}" => TooFewArguments,
        "Field (REG0) {Connection (Package (0) {})}" => MisplacedTerm,
        "Field (REG0) {Connection (Buffer (3) {1, 2})}" => MisplacedTerm,
        "Field (REG0) {Connection (Buffer (Local0) {1, 2})}" => MisplacedTerm,
        "Field (REG0) {Connection (ResourceTemplate () {FixedIO (1, 8)})}" => MisplacedTerm,
        "Field (REG0) {Connection (StartDependentFn (0, 0) {FixedIO (1, 8)})}" => MisplacedTerm,
        "Field (REG0, WordAcc, 2) {}" => ValueOutOfRange,
        "Field (REG0, Local0) {}" => NotConstant,
    }
}

#[test]
fn unusual_fields_are_printed_as_they_are_written() {
    assert_canonical(
        "\
Field (.ARG0, ByteAcc, NoLock, Preserve) {
    .ONES, 8,
    ONE_, 1,
    LOAD, 7,
    Offset (3),
    ABCD, 1,
    , 7
}",
    );
    translations! {
        "Field (REG0) {A, One}" => {
            let normal = flags(AccessType::Any, false, UpdateRule::Preserve);
            Operation::Field.of((path("REG0"), normal, unit("A", 1)))
        },
    }
}

#[test]
fn long_gaps_are_located_at_their_number() {
    let source = block("Field (REG0) {, 0x100000000}");
    let diagnostic = translate(&source).unwrap_err();
    assert!(source[diagnostic.position..].starts_with("0x100000000"));
}
