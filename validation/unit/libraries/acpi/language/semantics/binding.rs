// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that names mean what machines take them for: declarations, calls, labels and tags.

use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::language::document::diagnostic::Problem;

use crate::{assemble, compile, findings, inspect, is_faithful, path, problems, seal};

#[test]
fn names_are_known_from_their_declaration_on() {
    findings! {
        "Debug = LATE Name (LATE, 1) Debug = LATE" => ["LATE" UndefinedName];
        "MTH0 (1) Method (MTH0, 1) {} MTH0 (1)" => ["MTH0" UndefinedName];
        "Alias (LATE, SAME) Name (LATE, 1) Debug = SAME" => ["LATE" UndefinedName];
        "Scope (LATE) {} ThermalZone (LATE) {} Scope (LATE) {}" => ["LATE" UndefinedName];
        "Name (\\LATE.DATA, 1) ThermalZone (LATE) {}" => ["\\LATE.DATA" UndefinedName];
        "Field (REGI) {} OperationRegion (REGI, SystemIO, 0, 1)" => ["REGI" UndefinedName];
        "OperationRegion (REGI, SystemIO, REGI, 1)" => ["REGI" UndefinedName];
        "OperationRegion (REGI, SystemIO, 0, 2) Field (REGI) {AAAA, 8, Connection (LINK), BBBB, 8}
            Name (LINK, Buffer () {1})" => ["LINK" UndefinedName];
        "OperationRegion (REGI, SystemIO, 0, 1)
            Field (REGI) {AAAA, 8} IndexField (AAAA, BBBB) {BBBB, 8}" => ["BBBB" UndefinedName];
        "CreateByteField (BUFF, 0, BYTE) Name (BUFF, Buffer () {1}) Debug = BYTE" =>
            ["BUFF" UndefinedName];
        "ThermalZone (AAAA) {Debug = ^LATE} Name (LATE, 1)" => ["^LATE" UndefinedName];
        "Name (^DATA, 1) Scope (^) {} Method (MAIN) {Name (^MORE, 1) Name (^^DATA, 1)}" =>
            ["^DATA" UndefinedName] ["^" UndefinedName] ["^^DATA" UndefinedName];
        "Method (MAIN) {Local0 = Package (LATE) {1} Name (LATE, 2) Return (Local0)}" =>
            ["LATE" UndefinedName];
        "Name (LATE, 1) ThermalZone (AAAA) {ThermalZone (BBBB) {ThermalZone (CCCC) {
            Scope (^^LATE) {}}}}" => ["^^LATE" UndefinedName];
        "Name (LIST, Package () {GONE, LATE, LOST}) Name (LATE, 1)" =>
            ["GONE" UndefinedName] ["LOST" UndefinedName];
        "If (CondRefOf (LATE)) {} Name (LATE, 1)" => ;
        "Name (LIST, Package () {LATE, Package () {LATE}}) Name (LATE, 1)" => ;
        "Method (MAIN) {Local0 = Package () {LATE} Name (LATE, 1) Return (Local0)}" => ;
        "Method (MAIN) {Debug = LATE Name (LATE, 1)}" => ["LATE" UndefinedName];
        "Method (MAIN) {USER ()} Method (USER) {MAIN ()}" => ;
    }
}

#[test]
fn a_name_means_what_it_meant_when_it_was_read() {
    findings! {
        "Method (BARR, 1) {} Method (MAIN) {BARR (1) Name (BARR, 7) Debug = BARR}" => ;
        "Name (BARR, 1) Method (MAIN) {Debug = BARR Method (BARR, 1) {} BARR (1)}" => ;
        "Name (BARR, 1) ThermalZone (AAAA) {Debug = BARR Method (BARR, 1) {} BARR (1)}" => ;
        "Name (BARR, 1) Method (MAIN) {Local0 = Package () {BARR} Mutex (BARR) Release (BARR)}" => ;
    }
}

#[test]
fn lasting_names_outweigh_those_of_methods() {
    findings! {
        "Method (MAIN) {Name (\\ABCD, 1)} Method (ABCD, 2) {Return (Arg0 + Arg1)}
            Name (DATA, 0) Method (USER) {DATA = ABCD (1, 2)}" => ["\\ABCD" DuplicateName];
        "Method (MAIN) {Method (\\ABCD, 1) {}} Name (ABCD, 1)
            Name (DATA, 0) Method (USER) {DATA = ABCD}" => ["\\ABCD" DuplicateName];
        "Method (AAAA) {Method (BBBB) {Method (\\CCCC) {}} Method (\\CCCC, 2) {} CCCC (1, 2)}" => ["\\CCCC" DuplicateName];
    }
    problems! {
        "Method (MAIN) {Name (\\ABCD, 1)} Method (ABCD, 2) {} ABCD (1)" => WrongArgumentCount,
        "Method (MAIN) {Method (\\ABCD, 1) {}} Name (ABCD, 1) ABCD (1)" => NotCallable,
        "Method (MAIN) {Method (\\ABCD, 1) {}} Method (USER) {Method (\\ABCD, 2) {} ABCD (1, 2)}" =>
            WrongArgumentCount,
    }
    let external = Operation::External.of((path(""), 0_u8, 0_u8));
    let method = Operation::Method.of((path("\\"), 0_u8, (external,)));
    let outer = Operation::Method.of((path("MAIN"), 3_u8, (method,)));
    let terms = (outer, Operation::Name.of((path(""), 0_u8)));
    assert!(is_faithful(&seal(*b"SSDT", 2, &assemble(terms)), &()));
}

#[test]
fn everything_that_declares_a_name_makes_it_known() {
    let known = "Name (DATA, Buffer (9) {}) OperationRegion (REGI, SystemIO, 0, 9)
        Field (REGI) {INDX, 8, BANK, 8}";
    for declaration in [
        "Name (AAAA, 1)",
        "Method (AAAA) {}",
        "Mutex (AAAA)",
        "Event (AAAA)",
        "OperationRegion (AAAA, SystemIO, 0, 1)",
        "DataTableRegion (AAAA, \"OEM1\", \"\", \"\")",
        "PowerResource (AAAA, 0, 0) {}",
        "Processor (AAAA, 0) {}",
        "ThermalZone (AAAA) {}",
        "Device (AAAA) {Name (_ADR, 0)}",
        "Alias (DATA, AAAA)",
        "CreateBitField (DATA, 1, AAAA)",
        "CreateByteField (DATA, 1, AAAA)",
        "CreateWordField (DATA, 1, AAAA)",
        "CreateDWordField (DATA, 1, AAAA)",
        "CreateQWordField (DATA, 1, AAAA)",
        "CreateField (DATA, 1, 2, AAAA)",
        "Field (REGI) {AAAA, 8}",
        "IndexField (INDX, BANK) {AAAA, 8}",
        "BankField (REGI, BANK, 1) {AAAA, 8}",
    ] {
        let used = "Debug = RefOf (AAAA)";
        let source = format!("{known} {used} {declaration} {used} {declaration}");
        let found = inspect(&source).into_iter();
        let found = found.filter(|(word, _)| word == "AAAA");
        let problems: Vec<_> = found.map(|(_, problem)| problem).collect();
        let expected = [Problem::UndefinedName, Problem::DuplicateName];
        assert_eq!(problems, expected, "{declaration}");
    }
    findings! {
        "Debug = RefOf (AAAA) External (AAAA) Debug = RefOf (AAAA) External (AAAA)" =>
            ["AAAA" UndefinedName];
    }
}

#[test]
fn declarations_only_meet_in_the_same_scope() {
    findings! {
        "Name (MTH0, 1) ThermalZone (AAAA) {ThermalZone (BBBB) {ThermalZone (CCCC) {
            Method (^^MTH0) {}}}} Method (\\AAAA.MTH0) {}" => ["\\AAAA.MTH0" DuplicateName];
        "Name (PORT, 1) Name (RSRC, ResourceTemplate () {IO (Decode16, 1, 2, 3, 4, PORT)})" =>
            ["IO" DuplicateName];
        "ThermalZone (AAAA) {Name (PORT, 1)} Name (PORT, 1)
            Name (AAAA.RSRC, ResourceTemplate () {IO (Decode16, 1, 2, 3, 4, PORT)})" =>
            ["IO" DuplicateName];
        "ThermalZone (AAAA) {} Name (PORT, 1)
            Name (AAAA.RSRC, ResourceTemplate () {IO (Decode16, 1, 2, 3, 4, PORT)})" => ;
    }
}

#[test]
fn calls_agree_with_their_method() {
    for terms in [
        "Method (MTH0, 1) {} MTH0 (1)",
        "MTH0 (1, 2) Method (MTH0, 1) {}",
        "Method (MTH0) {} Return (MTH0)",
        "Method (MTH0) {} Return (MTH0 ())",
        "Method (MTH0, 2) {} Alias (MTH0, MTH1) MTH1 (1, 2)",
        "External (MTH0, MethodObj, , {IntObj, IntObj}) MTH0 (1, 2)",
        "Device (DEV0) {Method (MTH0, 1) {}} Device (DEV1) {Method (MTH0, 2) {} MTH0 (1, 2) ^DEV0.MTH0 (1)}",
        "Device (DEV0) {Method (MTH0, 1) {} Scope (\\) {Method (MTH0, 3) {} MTH0 (1, 2, 3)}}",
        "Method (MTH0, 1) {} Name (PACK, Package () {MTH0}) CondRefOf (MTH0, Local0)",
        "UNKN (1, 2, 3)",
        "Scope (UNKN) {} UNKN (1) UNKN (1, 2)",
        "_OSI (\"Linux\")",
        "External (UNKN) UNKN (1, 2)",
        "External (UNKN, UnknownObj) UNKN (1, 2)",
        "External (MTH0, MethodObj, , {IntObj}) External (MTH0, IntObj) MTH0 (1)",
        "External (MTH0, IntObj) Method (MTH0, 1) {} MTH0 (1)",
        "Alias (LATE, MTH1) Method (LATE, 2) {} MTH1 (1, 2)",
    ] {
        compile(terms);
    }
    problems! {
        "Method (MTH0, 1) {} MTH0 ()" => WrongArgumentCount,
        "Method (MAIN) {MTH0 ()} Method (MTH0, 1) {}" => WrongArgumentCount,
        "Method (MTH0, 1) {} Return (MTH0)" => WrongArgumentCount,
        "Method (MTH0) {} MTH0 (1)" => WrongArgumentCount,
        "Method (MTH0, 2) {} Alias (MTH0, MTH1) MTH1 (1)" => WrongArgumentCount,
        "External (MTH0, MethodObj, , {IntObj}) MTH0 (1, 2)" => WrongArgumentCount,
        "Device (DEV0) {Method (MTH0, 1) {}} \\DEV0.MTH0 ()" => WrongArgumentCount,
        "_OSI ()" => WrongArgumentCount,
        "Alias (GONE, SAME) SAME (1) SAME (1, 2)" => WrongArgumentCount,
        "\\ (1)" => NotCallable,
        "External (NUMB, IntObj) NUMB (1)" => NotCallable,
        "Name (NUMB, 1) Alias (NUMB, SAME) SAME (1)" => NotCallable,
        "Method (MTH0, 1) {} External (MTH0, IntObj) MTH0 (1, 2)" => WrongArgumentCount,
        "UNKN (1, 2, 3, 4, 5, 6, 7, 8)" => TooManyArguments,
    }
}

const RESOURCES: &str = "Name (_CRS, ResourceTemplate () {
    IO (Decode16, 0x10, 0x20, 1, 8, PORT)
    IRQ (Level, ActiveLow, Shared, LINE) {5}
    Memory32Fixed (ReadWrite, 0xFED00000, 0x400, BAR0)
    Interrupt (ResourceConsumer, Level, ActiveLow, Shared, , , INT0) {20}
    QWordMemory (, , , , , , 0, 1, 2, 3, 4, , , WIDE)
    GpioInt (Edge, ActiveHigh, Exclusive, PullUp, 5, \"\\\\_SB.GPI0\", , , PINS, RawDataBuffer () {1, 2}) {7}
})";

fn offset(operation: Operation, tag: &str) -> u64 {
    let word = match operation {
        Operation::CreateBitField => "CreateBitField",
        Operation::CreateByteField => "CreateByteField",
        Operation::CreateWordField => "CreateWordField",
        Operation::CreateDoubleWordField => "CreateDWordField",
        _ => "CreateQWordField",
    };
    let code = compile(&format!("{RESOURCES} {word} (_CRS, {tag}, FLD0)"));
    let start = code.windows(4).rposition(|bytes| bytes == b"_CRS").unwrap();
    let field = &code[start + 4..];
    match field[0] {
        0x0A => field[1].into(),
        0x0B => u16::from_le_bytes([field[1], field[2]]).into(),
        value => value.into(),
    }
}

#[test]
fn tags_are_offsets_into_their_buffer() {
    let line = 8;
    let window = line + 4;
    let interrupt = window + 12;
    let wide = interrupt + 9;
    let pins = wide + 46;
    for (operation, tag, expected) in [
        (Operation::CreateBitField, "PORT._DEC", 8),
        (Operation::CreateWordField, "PORT._MIN", 2),
        (Operation::CreateWordField, "PORT._MAX", 4),
        (Operation::CreateByteField, "PORT._LEN", 7),
        (Operation::CreateWordField, "LINE._INT", line + 1),
        (Operation::CreateBitField, "LINE._HE", line * 8 + 24),
        (Operation::CreateBitField, "BAR0._RW", window * 8 + 24),
        (Operation::CreateDoubleWordField, "BAR0._BAS", window + 4),
        (Operation::CreateDoubleWordField, "BAR0._LEN", window + 8),
        (Operation::CreateDoubleWordField, "INT0._INT", interrupt + 5),
        (Operation::CreateQuadWordField, "WIDE._MIN", wide + 14),
        (Operation::CreateQuadWordField, "WIDE._LEN", wide + 38),
        (Operation::CreateWordField, "PINS._PIN", pins + 23),
        (Operation::CreateWordField, "PINS._DBT", pins + 12),
        (Operation::CreateByteField, "PINS._VEN", pins + 23 + 2 + 10),
        (Operation::CreateDoubleWordField, "\\BAR0._BAS", window + 4),
    ] {
        assert_eq!(offset(operation, tag), expected, "{tag}");
    }
}

#[test]
fn tags_are_found_from_inner_scopes() {
    let code = compile(&format!(
        "Device (DEV0) {{ {RESOURCES} Method (_SRS, 1) {{
            CreateDWordField (Arg0, BAR0._BAS, BASE)
            CreateField (_CRS, ^BAR0._LEN, 32, SIZE)
            Return (\\DEV0.BAR0._LEN)
        }} }}"
    ));
    let base = Operation::CreateDoubleWordField.of((Token::Argument(0), 16_u8, path("BASE")));
    let size = Operation::CreateField.of((path("_CRS"), 160_u8, 32_u8, path("SIZE")));
    let length = Operation::Return.of((20_u8,));
    assert!(code.ends_with(&assemble((base, size, length))));
}

#[test]
fn labels_stand_beside_the_name_of_their_template() {
    let template = "ThermalZone (AAAA) {}
        Name (AAAA.RSRC, ResourceTemplate () {IO (Decode16, 1, 2, 3, 4, PORT)})";
    for tag in [
        "AAAA.PORT._MAX",
        "\\AAAA.PORT._MAX",
        "PORT._MAX",
        "\\PORT._MAX",
    ] {
        let code = compile(&format!("{template} CreateWordField (RSRC, {tag}, FLD0)"));
        let field = Operation::CreateWordField.of((path("RSRC"), 4_u8, path("FLD0")));
        assert!(code.ends_with(&assemble(field)), "{tag}");
    }
}

#[test]
fn unknown_tags_stay_names() {
    for tag in [
        "PORT._RW",
        "PORT.ABCD",
        "NONE._MIN",
        "LINE._",
        "PORT",
        "PORT._MIN._MIN",
    ] {
        let code = compile(&format!("{RESOURCES} CreateWordField (_CRS, {tag}, FLD0)"));
        let field = Operation::CreateWordField.of((path("_CRS"), path(tag), path("FLD0")));
        assert!(code.ends_with(&assemble(field)), "{tag}");
    }
}

#[test]
fn numbers_are_no_labels() {
    findings! {
        "Name (BUFF, Buffer (0x44434241) {}) Name (ABCD, 1)" => ;
        "Name (BUFF, Buffer () {0x41, 0x42}) Name (ABCD, 1)" => ;
    }
}

#[test]
fn tags_count_bits_or_bytes() {
    let position = |term: &str| {
        let code = compile(&format!("{RESOURCES} {term}"));
        let expected =
            |value: u8| code.ends_with(&assemble(Operation::Store.of((value, Token::Debug))));
        (0..=u8::MAX).find(|value| expected(*value))
    };
    assert_eq!(position("Debug = PORT._MIN"), Some(2));
    assert_eq!(position("Debug = PORT._DEC"), Some(8));
    assert_eq!(position("Debug = BAR0._RW"), Some(120));
    assert_eq!(offset(Operation::CreateBitField, "BAR0._BAS"), 16 * 8);
    let terms = format!("{RESOURCES} Device (DEV0) {{Device (DEV1) {{Debug = ^BAR0._BAS}}}}");
    let code = compile(&terms);
    let known = "External (PORT) External (_CRS)";
    assert_eq!(
        compile(&format!("{known} {RESOURCES} Debug = PORT._DEC"))[17..],
        compile(&format!("{RESOURCES} Debug = PORT._DEC"))
    );
    let kept = Operation::Store.of((path("^BAR0._BAS"), Token::Debug));
    assert!(code.ends_with(&assemble(kept)));
}

#[test]
fn vendor_data_of_serial_buses_has_a_tag() {
    let code = compile(
        "Name (_CRS, ResourceTemplate () {
            I2cSerialBusV2 (
                0x50, ControllerInitiated, 100000, AddressingMode7Bit, \"\\\\I2C1\",
                0, ResourceConsumer, BUS0, Exclusive, RawDataBuffer (2) {1, 2}
            )
        })
        CreateByteField (_CRS, BUS0._VEN, DATA)",
    );
    let field = Operation::CreateByteField.of((path("_CRS"), 18_u8, path("DATA")));
    assert!(code.ends_with(&assemble(field)));
}
