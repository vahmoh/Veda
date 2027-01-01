// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that programs travel between text and tables and know where bytes come from.

use acpi::bytecode::operation::Operation;
use acpi::foundation::error::Error;
use acpi::foundation::writer::Writer;
use acpi::language::document::diagnostic::{Diagnostic, Problem};
use acpi::language::document::program::{Block, Location, Program};
use acpi::table::system::header::HEADER_LENGTH;

use crate::{Randomness, assemble, block, name, seal, used_memory, write};

const FILES: &str = "\
DefinitionBlock (\"folder\\\\dsdt.aml\", \"DSDT\", 2, \"VENDOR\", \"FIRST\", 1) {
    Name (ABCD, 5)
}

DefinitionBlock (\"\", \"SSDT\", 2, \"VENDOR\", \"SECOND\", 0x20) {
    Method (MAIN) {
        Return (ABCD + 1)
    }
}
";

const SAMPLES: [&str; 24] = [
    r#"Name (_HID, EisaId ("PNP0A08"))"#,
    r#"Name (DATA, Package (6) {1, "text\n", Buffer (3) {1, 2}, \_SB.DEV0, Package () {}, Ones})"#,
    r#"Name (_STR, Unicode ("name")) Name (IDEN, ToUUID ("daffd814-6eba-4d8c-8a91-bc9bbf4aa301"))"#,
    r#"Name (_PLD, ToPLD (PLD_Revision = 2, PLD_Red = 0xFF, PLD_Panel = "TOP", PLD_Width = 7))"#,
    "Name (_CRS, ResourceTemplate () {IO (Decode16, 1, 1, 1, 1, PORT) IRQNoFlags () {1, 2}})",
    "Name (BUF1, ResourceTemplate () {StartDependentFn (0, 1) {DMA (TypeF, BusMaster, Transfer8) {4}}
        EndDependentFn () Interrupt (ResourceConsumer, Level, ActiveHigh, Shared) {32, 33}})",
    r#"Name (BUF0, ResourceTemplate () {WordBusNumber (ResourceProducer, MinFixed, MaxFixed,
        PosDecode, 0, 0, 0xFF, 0, 0x100, , , BUSN) VendorShort (VEND) {1, 2, 3}
        GpioInt (Edge, ActiveLow, Shared, PullUp, 0, "\\_SB.GPIO") {5}
        I2cSerialBusV2 (0x50, ControllerInitiated, 400000, AddressingMode7Bit, "\\_SB.I2C1")})"#,
    "OperationRegion (REGI, SystemIO, 0x10, 0x100)",
    r#"Field (REGI, AnyAcc, NoLock, Preserve) {FLD0, 8, Offset (4), AccessAs (ByteAcc, 0), , 3,
        Connection (GpioIo (Shared, PullNone, 0, 0, IoRestrictionNone, "GPIO") {2}), FLD1, 4}"#,
    "IndexField (FLD0, FLD1, ByteAcc, Lock, WriteAsOnes) {IDX0, 3}",
    "BankField (REGI, FLD0, 1 + 2, DWordAcc, NoLock, WriteAsZeros) {BNK0, 32}",
    "External (DEV1, MethodObj, IntObj, {StrObj, {IntObj, StrObj}}) External (\\_SB.DEV2.VALU)",
    "Method (MTH0, 2, Serialized, 3) {Return (Arg0 + Arg1 * 2 - (Local0 / 3 % 4))}",
    "Function (MTH1, {IntObj, StrObj}, {IntObj}) {Local0 = Local1 = ~Arg0 & 0xFF << 2}",
    r#"If (Arg0 == 1 && !(Local1 >= 2)) {Local0++} ElseIf (Local0 != "a") {Local1--}
        Else {Local2 [1] = 3}"#,
    "While (Local0 < 10 || MTH0 (1, 2) > 3) {If (Local1) {Break} Continue}",
    "Switch (ToInteger (Local0)) {Case (1) {Return (One)} Case (Package () {2, 3}) {Stall (1)}
        Default {Sleep (2)}}",
    r#"For (Local0 = 0, Local0 < 8, Local0++) {Printf ("%o is %s", Local0, "text")}"#,
    "Local0 ^= DerefOf (Local1) | CondRefOf (DATA, Local2) Debug = Local0 Local1 <<= 3",
    "CreateWordField (BUF0, BUSN._MAX, WRD0) CreateField (BUF0, 1, 3, BIT0)",
    "Processor (CPU0, 1, 0x810, 6) {} PowerResource (PWR0, 0, 1) {} ThermalZone (THRM) {}",
    r#"Event (EVT0) Mutex (MTX0, 1) DataTableRegion (TABL, "OEM1", "", "") Alias (DATA, SAME)"#,
    "Acquire (MTX0, 0xFFFF) Release (MTX0) Wait (EVT0, 5) Notify (DEV0, 0x80) Fatal (1, 2, 3)
        /* end */ // of the line",
    r#"Local3 = Match (DATA, MEQ, 1, MTR, 0, 0) + SizeOf (DATA) * LoadTable ("OEM1", "", "")"#,
];

fn encode(block: &Block<'_, '_>) -> Vec<u8> {
    let mut table = used_memory(block.length());
    block.encode(&mut Writer::new(&mut table)).unwrap();
    table
}

#[test]
fn every_block_becomes_a_table() {
    let mut memory = [0; 4096];
    let program = Program::parse(FILES, &(), &mut memory).unwrap();
    let names: Vec<String> = program
        .blocks()
        .map(|block| block.file_name().collect())
        .collect();
    assert_eq!(names, ["folder\\dsdt.aml", ""]);
    let tables: Vec<Vec<u8>> = program.blocks().map(|block| encode(&block)).collect();
    assert_eq!(tables[0][..4], *b"DSDT");
    assert_eq!(tables[0][36..], assemble(name("ABCD", 5_u8)));
    assert_eq!(tables[1][..4], *b"SSDT");
    assert_eq!(tables[1][16..24], *b"SECOND\0\0");
    assert_eq!(tables[1][24..28], [0x20, 0, 0, 0]);
    let text = program.to_string();
    assert_eq!(text, FILES);
    let texts: Vec<String> = program.blocks().map(|block| block.to_string()).collect();
    assert_eq!(texts.join("\n"), FILES);
    assert_eq!(program.inspect().count(), 0);
}

#[test]
fn text_without_blocks_is_an_empty_program() {
    for source in ["", " \n ", "// nothing\n", "/* nothing */"] {
        let mut memory = [0; 1024];
        let program = Program::parse(source, &(), &mut memory).unwrap();
        assert_eq!(program.blocks().count(), 0);
        assert_eq!(program.to_string(), "");
        assert_eq!(program.inspect().count(), 0);
    }
    let mut memory = [0; 1024];
    let refused = Program::parse("Name (ABCD, 5)", &(), &mut memory).unwrap_err();
    assert_eq!(refused.problem, Problem::MisplacedTerm);
}

#[test]
fn every_term_knows_its_origin() {
    let source = block("Name (ABCD, 5) Method (MAIN) { Local0 = ABCD + One }");
    let mut memory = [0; 4096];
    let program = Program::parse(&source, &(), &mut memory).unwrap();
    let table = write(&program);
    let block = program.blocks().next().unwrap();
    let locations: Vec<Location> = block.locations().collect();
    let origins: Vec<(usize, &str)> = locations
        .iter()
        .map(|location| {
            let rest = &source[location.source..];
            let length = rest.find([' ', ',', ')', '\n']).unwrap();
            (location.encoded - HEADER_LENGTH, &rest[..length])
        })
        .collect();
    assert_eq!(
        origins,
        [
            (0, "Name"),
            (1, "ABCD"),
            (5, "5"),
            (7, "Method"),
            (9, "MAIN"),
            (13, "{"),
            (14, "+"),
            (15, "ABCD"),
            (19, "One"),
            (20, "Local0"),
        ]
    );
    let decoded = Program::decode(&table, &(), &mut memory).unwrap();
    let block = decoded.blocks().next().unwrap();
    for location in block.locations() {
        assert!(location.encoded >= location.source, "{location:?}");
    }
    assert_eq!(block.file_name().count(), 0);
}

#[test]
fn tables_survive_the_way_through_text() {
    let code = assemble(&(
        name("ABCD", "text"),
        Operation::Device.of((crate::path("DEV0"), name("_ADR", 0_u8))),
    ));
    let table = seal(*b"SSDT", 2, &code);
    let mut memory = [0; 4096];
    let text = Program::decode(&table, &(), &mut memory)
        .unwrap()
        .to_string();
    let program = Program::parse(&text, &(), &mut memory).unwrap();
    let again = write(&program);
    assert_eq!(again[..9], table[..9]);
    assert_eq!(again[10..28], table[10..28]);
    assert_eq!(again[36..], table[36..]);
}

#[test]
fn broken_tables_are_refused() {
    let table = seal(*b"SSDT", 2, &[0x08]);
    let mut memory = [0; 4096];
    let end = Error::UnexpectedEnd { position: 37 };
    assert_eq!(
        Program::decode(&table, &(), &mut memory).unwrap_err(),
        Diagnostic {
            position: 37,
            problem: Problem::Invalid(end),
        }
    );
    for length in 0..table.len() {
        assert!(Program::decode(&table[..length], &(), &mut memory).is_err());
    }
}

#[test]
fn full_writers_are_noticed() {
    let mut memory = [0; 4096];
    let program = Program::parse(FILES, &(), &mut memory).unwrap();
    for block in program.blocks() {
        for size in 0..block.length() {
            let mut table = used_memory(size);
            let refused = block.encode(&mut Writer::new(&mut table));
            assert_eq!(refused, Err(Error::InsufficientSpace));
        }
    }
}

fn pieces(source: &str) -> Vec<&str> {
    let is_word = |character: char| character.is_alphanumeric() || character == '_';
    let mut pieces = Vec::new();
    let mut rest = source;
    while let Some(first) = rest.chars().next() {
        let word = rest.find(|character| !is_word(character));
        let length = match word.unwrap_or(rest.len()) {
            0 => first.len_utf8(),
            length => length,
        };
        let (piece, remainder) = rest.split_at(length);
        pieces.push(piece);
        rest = remainder;
    }
    pieces
}

fn damage<'source>(
    program: &mut Vec<&'source str>,
    supply: &[&'source str],
    randomness: &mut Randomness,
) {
    let position = randomness.below(program.len());
    let other = randomness.below(program.len());
    let piece = supply[randomness.below(supply.len())];
    match randomness.below(5) {
        0 if program.len() > 1 => _ = program.remove(position),
        1 => program.insert(position, program[other]),
        2 => program.swap(position, other),
        3 => program.insert(position, piece),
        _ => program[position] = piece,
    }
}

#[test]
fn damaged_text_is_refused_or_keeps_its_meaning() {
    let samples = SAMPLES.map(block);
    let supply: Vec<&str> = SAMPLES.iter().flat_map(|sample| pieces(sample)).collect();
    let mut randomness = Randomness::new(41);
    let mut memory = used_memory(1 << 16);
    let mut survivors = 0;
    for round in 0..4000 {
        let mut damaged = pieces(&samples[round % samples.len()]);
        for _ in 0..=randomness.below(3) {
            damage(&mut damaged, &supply, &mut randomness);
        }
        let source = damaged.concat();
        let program = match Program::parse(&source, &(), &mut memory) {
            Ok(program) => program,
            Err(diagnostic) => {
                assert!(source.is_char_boundary(diagnostic.position), "{source}");
                continue;
            }
        };
        survivors += 1;
        for diagnostic in program.inspect() {
            assert!(source.is_char_boundary(diagnostic.position), "{source}");
        }
        let tables: Vec<Vec<u8>> = program.blocks().map(|block| encode(&block)).collect();
        for text in [format!("{program}"), format!("{program:#}")] {
            let mut memory = used_memory(1 << 16);
            let again = Program::parse(&text, &(), &mut memory).unwrap();
            let again = again.blocks().map(|block| encode(&block));
            assert!(again.eq(tables.iter().cloned()), "{source}\n{text}");
        }
    }
    assert!((400..3600).contains(&survivors), "{survivors}");
}
