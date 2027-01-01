// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that data tables are read from text and written as text, down to every label.

use acpi::foundation::checksum::{sum, verify};
use acpi::foundation::error::Error;
use acpi::foundation::writer::Writer;
use acpi::language::document::definition::{Definition, Listing};
use acpi::language::document::diagnostic::{Diagnostic, Problem};

use crate::{Randomness, seal, used_memory};

fn define(source: &str) -> Result<Vec<u8>, Diagnostic> {
    let mut memory = [0; 4096];
    let definition = Definition::parse(source, &mut memory)?;
    let mut table = used_memory(definition.length());
    definition.encode(&mut Writer::new(&mut table)).unwrap();
    Ok(table)
}

fn problem(source: &str) -> (usize, Problem) {
    let diagnostic = define(source).unwrap_err();
    (diagnostic.position, diagnostic.problem)
}

const COMPLETE: &str = r#"
/* A table that no compiler knows. */
[000h 0000   4]    Signature : "OEM1"    [Four characters]
[004h 0004   4] Table Length : 00000000  // is computed
                    Revision : 02
                    Checksum : 00
                      Oem ID : "VENDOR"
                Oem Table ID : "PRODUCT"
                Oem Revision : 20260101
             Asl Compiler ID : ACPI
       Asl Compiler Revision : 0x00000001

Label : StartRecord
UINT8 : 11
UINT16 : $EndRecord - $StartRecord  // length of the record
UINT24 : 112233
UINT32 : 11223344
UINT40 : 1122334455
UINT48 : 112233445566
UINT56 : 11223344556677
UINT64 : 1122334455667788
String : "This is a string"
Unicode : "Wide [é]"
GUID : 11223344-5566-7788-99aa-bbccddeeff00
DevicePath : "\PciRoot(0)\Pci(0x1f,1)\Usb(0,0)"
Buffer : 00 11 22 33 44 55 \
         66, 77, 88 /* more */ 99 \
         aa bb 0xcc dd ee ff
UINT8 : 22
Label : EndRecord

Raw Table Data: Length 42
    0000: this is ignored
"#;

#[test]
fn every_type_has_its_bytes() {
    let mut content = vec![0x11, 0x98, 0x00];
    content.extend([0x33, 0x22, 0x11]);
    content.extend([0x44, 0x33, 0x22, 0x11]);
    content.extend([0x55, 0x44, 0x33, 0x22, 0x11]);
    content.extend([0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
    content.extend([0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
    content.extend([0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);
    content.extend(b"This is a string\0");
    content.extend(b"W\0i\0d\0e\0 \0[\0\xE9\0]\0\0\0");
    content.extend([0x44, 0x33, 0x22, 0x11, 0x66, 0x55, 0x88, 0x77]);
    content.extend([0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x00]);
    content.extend(b"\\PciRoot(0)\\Pci(0x1f,1)\\Usb(0,0)\0");
    content.extend((0..16).map(|digit| digit * 0x11_u8));
    content.push(0x22);
    content[1] = u8::try_from(content.len()).unwrap();
    let table = define(COMPLETE).unwrap();
    assert_eq!(table[36..], content);
    assert_eq!(table.len(), 36 + content.len());
    assert_eq!(table[..4], *b"OEM1");
    assert_eq!(
        table[4..8],
        u32::try_from(table.len()).unwrap().to_le_bytes()
    );
    assert_eq!(
        table[10..36],
        *b"VENDORPRODUCT\0\x01\x01\x26\x20ACPI\x01\0\0\0"
    );
    assert_eq!(verify(&table), Ok(()));
}

#[test]
fn expressions_follow_the_rules_of_the_language() {
    for (expression, value) in [
        ("0", 0),
        ("10", 0x10),
        ("0X1f", 0x1F),
        ("FFFFFFFFFFFFFFFF", u64::MAX),
        ("1 + 2 * 3", 7),
        ("(1 + 2) * 3", 9),
        ("10 - 1 - 1", 0xE),
        ("20 / 3 % 4", 2),
        ("1 << 4 | 3", 0x13),
        ("80 >> 3 >> 1", 8),
        ("6 & 3 ^ 1 | 8", 0xB),
        ("~0", u64::MAX),
        ("~~5", 5),
        ("!5", 0),
        ("!0 + 1", 2),
        ("!!7", 1),
        ("~!0", u64::MAX - 1),
        ("3 < 4", 1),
        ("3 > 4", 0),
        ("4 <= 4", 1),
        ("4 >= 5", 0),
        ("4 == 4 != 0", 1),
        ("1 && 0 || 2", 1),
        ("0 || 0", 0),
        ("0 - 1", u64::MAX),
        ("1 << 40", 0),
        ("((((1))))+((2))", 3),
        ("$Here", 8),
        ("$There - $Here", 0x18),
        ("$There/*comment*/+1 // end", 0x21),
        ("1 \\\n + 1", 2),
        ("1 \\ \t \n + 1", 2),
        ("(5 - 3) * (2 + 1) [odd]", 6),
    ] {
        let source = format!(
            "UINT64 : {expression}\nLabel : Here\nBuffer : {}\nLabel : There",
            "0 ".repeat(24)
        );
        let table = define(&source).map_err(|problem| format!("{expression}: {problem}"));
        assert_eq!(table.unwrap()[..8], value.to_le_bytes(), "{expression}");
    }
}

#[test]
fn mistakes_are_located() {
    for (source, position, expected) in [
        ("UINT8 : 100", 8, Problem::ValueOutOfRange),
        ("UINT8 : 0 - 1", 8, Problem::ValueOutOfRange),
        (
            "UINT32 : 5 / 0",
            14,
            Problem::Invalid(Error::DivisionByZero),
        ),
        ("UINT8 : $None", 8, Problem::UndefinedName),
        ("UINT8 : $", 8, Problem::UndefinedName),
        ("UINT8 : xyz", 8, Problem::InvalidNumber),
        ("UINT8 : ", 8, Problem::InvalidNumber),
        ("UINT8 : 1 +", 11, Problem::InvalidNumber),
        ("UINT8 : 1 +\nUINT8 : 2", 11, Problem::InvalidNumber),
        ("UINT8 :\nUINT8 : 5", 7, Problem::InvalidNumber),
        ("UINT8 : (1", 10, Problem::Expected(")")),
        ("UINT8 : 1)", 9, Problem::UnexpectedCharacter),
        ("UINT8 : 1 2", 10, Problem::Expected("the end of the line")),
        (
            "UINT8 : 1 ++ 2",
            10,
            Problem::Expected("the end of the line"),
        ),
        ("UINT8 1", 7, Problem::Expected(":")),
        (
            "UINT9 : 1",
            7,
            Problem::Expected("the type or the name of a field"),
        ),
        (
            "Label : A\nLabel : B\nLabel : A",
            28,
            Problem::DuplicateName,
        ),
        ("Label : a-b", 9, Problem::Expected("the end of the line")),
        ("Label : \"a\"", 8, Problem::InvalidName),
        ("Label :", 7, Problem::InvalidName),
        ("Label :\nUINT8 : 5", 7, Problem::InvalidName),
        (
            "Signature : \"TOOLONG\"",
            12,
            Problem::Invalid(Error::ValueOutOfRange),
        ),
        ("String : \"open", 9, Problem::UnterminatedText),
        ("String : \"open\n\"", 9, Problem::UnterminatedText),
        (
            "String : \"a\" b",
            13,
            Problem::Expected("the end of the line"),
        ),
        ("GUID : 1234", 7, Problem::Invalid(Error::InvalidText)),
        ("Buffer : 1 100", 11, Problem::ValueOutOfRange),
        ("Buffer : 1 zz", 11, Problem::InvalidNumber),
        ("UINT8 : 1 /* open", 10, Problem::UnterminatedComment),
        ("UINT8 : 1 [open\n]", 10, Problem::UnterminatedComment),
        (
            "\\ UINT8 : 1",
            9,
            Problem::Expected("the type or the name of a field"),
        ),
    ] {
        assert_eq!(problem(source), (position, expected), "{source}");
    }
    let nested = format!("UINT8 : {}1{}", "(".repeat(64), ")".repeat(64));
    assert_eq!(define(&nested), Ok(vec![1]));
    let nested = format!("UINT8 : {}1{}", "(".repeat(65), ")".repeat(65));
    assert_eq!(problem(&nested), (8 + 64, Problem::NestedTooDeeply));
    let nested = format!("UINT8 : {}1", "~".repeat(65));
    assert_eq!(problem(&nested).1, Problem::NestedTooDeeply);
}

#[test]
fn labels_may_contain_underscores() {
    assert_eq!(define("Label : A_1\nUINT8 : $A_1 + 5"), Ok(vec![5]));
}

#[test]
fn values_end_with_their_line() {
    for (source, expected) in [
        ("String :\nUINT8 : 5", vec![0, 5]),
        ("Buffer :\nUINT8 : 5", vec![5]),
        ("Buffer : 1,\nUINT8 : 5", vec![1, 5]),
        ("Buffer : 1 ,, 2", vec![]),
        ("Buffer : 1 \\\n , 2", vec![1, 2]),
        ("String : one // two", b"one\0".to_vec()),
        ("String : one /* two */", b"one\0".to_vec()),
        ("String : one /two", b"one /two\0".to_vec()),
        ("String : one [two]", b"one\0".to_vec()),
        ("Asl Compiler ID : A//B", b"A\0\0\0".to_vec()),
        ("Asl Compiler ID : A/*B*/", b"A\0\0\0".to_vec()),
        ("UINT8 : 5\nRaw Table Data\nUINT8 : 6", vec![5]),
        ("UINT8 : 5\nraw table data : 1\nnonsense", vec![5]),
        ("UINT8 : 8 / 2 /* 1 */ + 1 // 3", vec![5]),
    ] {
        if expected.is_empty() {
            assert!(define(source).is_err(), "{source}");
        } else {
            assert_eq!(define(source), Ok(expected), "{source}");
        }
    }
}

#[test]
fn every_field_needs_its_room() {
    let table = define(COMPLETE).unwrap();
    let mut memory = [0; 64];
    let definition = Definition::parse(COMPLETE, &mut memory).unwrap();
    for size in 0..table.len() {
        let mut short = used_memory(size);
        let refused = definition.encode(&mut Writer::new(&mut short));
        assert_eq!(refused, Err(Error::InsufficientSpace), "{size}");
    }
    for source in ["Buffer : 1 2 3", "String : ab", "Unicode : a", "UINT24 : 1"] {
        let mut memory = [0; 0];
        let definition = Definition::parse(source, &mut memory).unwrap();
        for size in 0..definition.length() {
            let mut short = used_memory(size);
            let refused = definition.encode(&mut Writer::new(&mut short));
            assert_eq!(refused, Err(Error::InsufficientSpace), "{source} {size}");
        }
    }
}

#[test]
fn only_tables_are_sealed() {
    let header = COMPLETE.split("Label").next().unwrap();
    let table = define(header).unwrap();
    assert_eq!(table[4..8], [36, 0, 0, 0]);
    assert_eq!(verify(&table), Ok(()));
    let short = define(header.split("Asl").next().unwrap()).unwrap();
    assert_eq!((short.len(), &short[4..10]), (28, &[0, 0, 0, 0, 2, 0][..]));
    assert_eq!(
        define("Signature : \"TEST\"\nUINT8 : 5"),
        Ok(b"TEST\x05".to_vec())
    );
    let facility = format!("Signature : \"FACS\"\nBuffer : {}", "FF ".repeat(60));
    let table = define(&facility).unwrap();
    assert_eq!(table[4..8], [64, 0, 0, 0]);
    assert!(table[8..].iter().all(|byte| *byte == 0xFF));
    let other = format!(
        "Buffer : 54\nSignature : \"EST\"\nBuffer : {}",
        "FF ".repeat(60)
    );
    assert!(
        define(&other).unwrap()[5..]
            .iter()
            .all(|byte| *byte == 0xFF)
    );
}

#[test]
fn tables_are_listed_and_read_back() {
    let table = seal(*b"OEMX", 3, &(0..37).collect::<Vec<u8>>());
    let text = Listing::new(&table).to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "               Signature : \"OEMX\"",
            "            Table Length : 00000049",
            "                Revision : 03",
            "                Checksum : B7",
            "                  Oem ID : \"TESTER\"",
            "            Oem Table ID : \"HARNESS \"",
            "            Oem Revision : 00000001",
            "         Asl Compiler ID : \"ACPI\"",
            "   Asl Compiler Revision : 00000001",
            "                  Buffer : 00 01 02 03 04 05 06 07 08 09 0A 0B 0C 0D 0E 0F",
            "                  Buffer : 10 11 12 13 14 15 16 17 18 19 1A 1B 1C 1D 1E 1F",
            "                  Buffer : 20 21 22 23 24",
        ]
    );
    assert_eq!(define(&text), Ok(table));
}

#[test]
fn a_table_may_consist_of_its_header() {
    let table = seal(*b"OEMX", 3, &[]);
    let text = Listing::new(&table).to_string();
    assert_eq!(text.lines().count(), 9, "{text}");
    assert_eq!(define(&text), Ok(table));
}

#[test]
fn the_control_structure_is_listed_without_a_checksum() {
    let mut table = [0xEE; 64];
    table[..8].copy_from_slice(b"FACS\x40\0\0\0");
    let text = Listing::new(&table).to_string();
    let start = "               Signature : \"FACS\"\n            Table Length : 00000040\n";
    assert!(
        text.starts_with(&format!("{start}                  Buffer : EE EE")),
        "{text}"
    );
    assert_eq!(define(&text), Ok(table.to_vec()));
}

#[test]
fn unusual_tables_are_listed_as_bytes() {
    assert_eq!(Listing::new(&[]).to_string(), "");
    let text = Listing::new(&[1, 2]).to_string();
    assert_eq!(text, "                  Buffer : 01 02\n");
    let table = seal(*b"OEMX", 3, &[1, 2, 3]);
    let mut damaged = Vec::from([table[..38].to_vec(), [&table[..], &[0]].concat()]);
    for (position, value) in [(0, b'"'), (4, 40), (9, 0), (11, 0), (29, 0x80)] {
        let mut table = table.clone();
        table[position] = value;
        table[37] = table[37].wrapping_sub(sum(&table));
        damaged.push(table);
        damaged.last_mut().unwrap()[38] += u8::from(position == 9);
    }
    for table in damaged {
        let text = Listing::new(&table).to_string();
        assert!(!text.contains("Signature"), "{text}");
        assert_eq!(define(&text), Ok(table));
    }
}

#[test]
fn labels_are_found_among_many() {
    let mut randomness = Randomness::new(17);
    for count in [0, 1, 2, 3, 7, 64, 200] {
        let names: Vec<String> = (0..count)
            .map(|index| format!("L{}x{index}", randomness.below(50)))
            .collect();
        let references = names.iter().map(|name| format!("UINT16 : ${name}\n"));
        let labels = names
            .iter()
            .map(|name| format!("UINT8 : 0\nLabel : {name}\n"));
        let source: String = references.chain(labels).collect();
        let table = define(&source).unwrap();
        for (index, offset) in table.chunks(2).take(count).enumerate() {
            let offset = usize::from(u16::from_le_bytes(offset.try_into().unwrap()));
            assert_eq!(offset, 2 * count + index + 1);
        }
    }
}

#[test]
fn many_labels_are_sorted_quickly() {
    let count = 30_000;
    let mut memory = vec![0; count * 12];
    let mut randomness = Randomness::new(5);
    let mut shuffled: Vec<_> = (0..count).collect();
    for position in 0..count {
        shuffled.swap(position, randomness.below(count));
    }
    let rising: Vec<_> = (0..count).collect();
    let falling: Vec<_> = (0..count).rev().collect();
    for order in [rising, falling, shuffled] {
        let labels = order.iter().map(|number| format!("Label : L{number}\n"));
        let source = format!(
            "{}UINT8 : $L0 + $L{}",
            labels.collect::<String>(),
            count - 1
        );
        let definition = Definition::parse(&source, &mut memory).unwrap();
        assert_eq!(definition.length(), 1);
    }
}

#[test]
fn every_amount_of_memory_is_survived() {
    let mut memory = [0; 64];
    for size in 0..64 {
        let result = Definition::parse("Label : A\nLabel : B\nUINT8 : $B", &mut memory[..size]);
        if size < 24 {
            assert_eq!(result.unwrap_err().problem, Problem::OutOfMemory);
        } else {
            let definition = result.unwrap();
            assert_eq!(definition.length(), 1);
            let refused = definition.encode(&mut Writer::new(&mut []));
            assert_eq!(refused, Err(Error::InsufficientSpace));
        }
    }
}

#[test]
fn noise_and_damage_always_end() {
    let pieces = [
        "UINT8",
        "UINT64",
        "Buffer",
        "Label",
        "String",
        "GUID",
        " : ",
        ":",
        "\n",
        " ",
        "1",
        "FF",
        "$A",
        "A",
        "(",
        ")",
        "+",
        "-",
        "/",
        "%",
        "<<",
        "!",
        "~",
        "&&",
        "\"",
        "[",
        "]",
        "/*",
        "*/",
        "//",
        "\\",
        "\\\n",
        "é",
        "Signature",
        "UINT8 : ",
        "\nLabel : A\n",
        "\nUINT8 : $A - 1\n",
    ];
    let mut randomness = Randomness::new(29);
    let mut successes = 0;
    for _ in 0..6000 {
        let count = randomness.below(16);
        let source: String = (0..count)
            .map(|_| pieces[randomness.below(pieces.len())])
            .collect();
        match define(&source) {
            Ok(table) => {
                successes += 1;
                assert_eq!(define(&Listing::new(&table).to_string()), Ok(table));
            }
            Err(diagnostic) => assert!(diagnostic.position <= source.len()),
        }
    }
    assert!(successes > 300, "{successes}");
    for position in (0..COMPLETE.len()).filter(|position| COMPLETE.is_char_boundary(*position)) {
        let _ = define(&COMPLETE[..position]);
        let _ = define(&COMPLETE[position..]);
    }
}
