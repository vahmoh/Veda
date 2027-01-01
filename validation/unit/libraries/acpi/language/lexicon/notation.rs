// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of values with their own notation: identifiers, wide text and device locations.

use acpi::bytecode::assembly::Buffer;
use acpi::foundation::identifier::{CompressedIdentifier, UniversallyUniqueIdentifier};
use acpi::language::document::diagnostic::Problem;

use crate::{assert_canonical, block, compile, encode, name, problems, translate, translations};

fn location(attributes: &str) -> Vec<u8> {
    let code = compile(&format!("Name (_PLD, ToPLD ({attributes}))"));
    let start = code.len() - usize::from(code[8]);
    assert_eq!(code[..6], *b"\x08_PLD\x11");
    code[start..].to_vec()
}

#[test]
fn identifiers_are_numbers_and_buffers() {
    let identifier = "E5C937D0-3553-4D7A-9117-EA4D19C3434D";
    let unique = encode(&UniversallyUniqueIdentifier::parse(identifier).unwrap());
    let compressed = |text: &str| CompressedIdentifier::parse(text).unwrap().value();
    translations! {
        "Name (_HID, EisaId (\"PNP0C09\"))" => name("_HID", compressed("PNP0C09")),
        "Name (_HID, EISAID (\"ABC1234\"))" => name("_HID", compressed("ABC1234")),
        "Name (GUID, ToUUID (\"E5C937D0-3553-4D7A-9117-EA4D19C3434D\"))" => {
            name("GUID", Buffer(&unique))
        },
        "Name (GUID, touuid (\"e5c937d0-3553-4d7a-9117-ea4d19c3434d\"))" => {
            name("GUID", Buffer(&unique))
        },
    }
    problems! {
        "Name (_HID, EisaId (\"PNP0C0\"))" => InvalidIdentifier,
        "Name (_HID, EisaId (\"PNPXYZW\"))" => InvalidIdentifier,
        "Name (_HID, EisaId (1))" => Expected("a text"),
        "Name (GUID, ToUUID (\"E5C937D0-3553-4D7A-9117-EA4D19C3434\"))" => InvalidIdentifier,
        "Name (GUID, ToUUID ())" => Expected("a text"),
    }
}

#[test]
fn wide_text_has_a_wide_terminator() {
    translations! {
        "Name (_STR, Unicode (\"\"))" => name("_STR", Buffer(&[0, 0])),
        "Name (_STR, Unicode (\"A\\\"B\"))" => name("_STR", Buffer(b"A\0\"\0B\0\0\0")),
        "Name (_STR, Unicode (\"\\xE9\"))" => name("_STR", Buffer(&[0xE9, 0, 0, 0])),
    }
    problems! {
        "Name (_STR, Unicode (\"\\y\"))" => InvalidEscape,
        "Name (_STR, Unicode (Local0))" => Expected("a text"),
    }
}

#[test]
fn every_attribute_has_its_place() {
    for (attribute, low, width) in [
        ("IgnoreColor", 7, 1),
        ("Red", 8, 8),
        ("Green", 16, 8),
        ("Blue", 24, 8),
        ("Width", 32, 16),
        ("Height", 48, 16),
        ("UserVisible", 64, 1),
        ("Dock", 65, 1),
        ("Lid", 66, 1),
        ("Panel", 67, 3),
        ("VerticalPosition", 70, 2),
        ("HorizontalPosition", 72, 2),
        ("Shape", 74, 4),
        ("GroupOrientation", 78, 1),
        ("GroupToken", 79, 8),
        ("GroupPosition", 87, 8),
        ("Bay", 95, 1),
        ("Ejectable", 96, 1),
        ("EjectRequired", 97, 1),
        ("CabinetNumber", 98, 8),
        ("CardCageNumber", 106, 8),
        ("Reference", 114, 1),
        ("Rotation", 115, 4),
        ("Order", 119, 5),
        ("Reserved", 124, 4),
        ("VerticalOffset", 128, 16),
        ("HorizontalOffset", 144, 16),
    ] {
        let highest: u32 = (1 << width) - 1;
        for value in [1, 1 << (width - 1), highest] {
            let mut expected = [0; 20];
            expected[0] = 2;
            for bit in (0..width).filter(|bit| value >> bit & 1 != 0) {
                let position: usize = low + bit;
                expected[position / 8] |= 1 << (position % 8);
            }
            let source = format!("PLD_{attribute} = {value}");
            assert_eq!(location(&source), expected, "{source}");
        }
        let source = format!("Name (_PLD, ToPLD (PLD_{attribute} = {}))", highest + 1);
        let problem = translate(&block(&source)).unwrap_err().problem;
        assert_eq!(problem, Problem::ValueOutOfRange, "{source}");
    }
    for revision in [1, 0x40, 0x7F] {
        let length = if revision == 1 { 16 } else { 20 };
        let mut expected = vec![0; length];
        expected[0] = revision;
        assert_eq!(location(&format!("PLD_Revision = {revision}")), expected);
    }
}

#[test]
fn locations_are_packed_bit_by_bit() {
    let mut expected = [0; 20];
    expected[0] = 2;
    assert_eq!(location(""), expected);
    assert_eq!(location("PLD_Revision = 1"), [&[1][..], &[0; 15]].concat());
    expected[0] = 0x82;
    expected[1] = 0x11;
    expected[2] = 0x22;
    expected[3] = 0x33;
    expected[4..6].copy_from_slice(&0x1234_u16.to_le_bytes());
    expected[6..8].copy_from_slice(&0x5678_u16.to_le_bytes());
    let visible: u64 = 1
        | 4 << 3
        | 1 << 6
        | 2 << 8
        | 8 << 10
        | 1 << 14
        | 0x5A << 15
        | 0xA5 << 23
        | 1 << 32
        | 1 << 33
        | 0xC3 << 34
        | 0x3C << 42
        | 9 << 51
        | 0x15 << 55;
    expected[8..16].copy_from_slice(&visible.to_le_bytes());
    expected[16..18].copy_from_slice(&0xABCD_u16.to_le_bytes());
    expected[18..20].copy_from_slice(&0xEF01_u16.to_le_bytes());
    let attributes = "PLD_Revision = 2, PLD_IgnoreColor = 1, PLD_Red = 0x11, PLD_Green = 0x22,
        PLD_Blue = 0x33, PLD_Width = 0x1234, PLD_Height = 0x5678, PLD_UserVisible = 1,
        PLD_Panel = \"FRONT\", PLD_VerticalPosition = \"CENTER\", PLD_HorizontalPosition = \"RIGHT\",
        PLD_Shape = \"CHAMFERED\", PLD_GroupOrientation = 1, PLD_GroupToken = 0x5A,
        PLD_GroupPosition = 0xA5, PLD_Ejectable = 1, PLD_EjectRequired = 1,
        PLD_CabinetNumber = 0xC3, PLD_CardCageNumber = 0x3C, PLD_Rotation = 9, PLD_Order = 0x15,
        PLD_VerticalOffset = 0xABCD, PLD_HorizontalOffset = 0xEF01,";
    assert_eq!(location(attributes), expected);
    problems! {
        "Name (_PLD, ToPLD (PLD_Color = 1))" => Expected("a location attribute"),
        "Name (_PLD, ToPLD (PLD_Dock, 1))" => Expected("="),
        "Name (_PLD, ToPLD (PLD_Revision = 128))" => ValueOutOfRange,
        "Name (_PLD, ToPLD (PLD_Panel = \"INSIDE\"))" => InvalidIdentifier,
        "Name (_PLD, ToPLD (PLD_Dock = 1 PLD_Lid = 1))" => Expected(","),
    }
}

#[test]
fn values_are_printed_in_their_notation() {
    for value in [
        "EisaId (\"PNP0C09\")",
        "ToUUID (\"e5c937d0-3553-4d7a-9117-ea4d19c3434d\")",
        "ToUUID (\"2d1a4c0e-9b6f-11ee-8c90-0242ac120002\")",
        "ToUUID (\"2d1a4c0e-9b6f-51ee-bc90-0242ac120002\")",
        "Unicode (\"Wide \\\"text\\\"\")",
        "Unicode (\"Four\")",
        "Package () {\n    \"one\",\n    ToUUID (\"0811b06e-4a27-44f9-8d60-3cbbc22e7b48\"),\n    2\n}",
    ] {
        assert_canonical(&format!("Name (_HID, {value})"));
    }
    assert_canonical(
        "\
Name (_PLD, Package () {
    ToPLD (
        PLD_Revision = 2,
        PLD_IgnoreColor = 1,
        PLD_UserVisible = 1,
        PLD_Panel = \"FRONT\",
        PLD_Shape = \"CHAMFERED\",
        PLD_GroupPosition = 0xA5,
        PLD_VerticalOffset = 0xABCD
    )
})",
    );
    for attributes in [
        "PLD_Revision = 0",
        "PLD_Revision = 1,\n    PLD_IgnoreColor = 1",
    ] {
        assert_canonical(&format!("Name (_PLD, ToPLD (\n    {attributes}\n))"));
    }
}

#[test]
fn similar_values_stay_as_they_are() {
    for value in [
        "0x41D0",
        "0x12345678",
        "Buffer () {0x41, 0x00, 0x42, 0x00}",
        "Buffer () {0x41, 0x00, 0x07, 0x00, 0x43, 0x00, 0x00, 0x00}",
        "Buffer () {0x41, 0x00, 0x42, 0x00, 0x43, 0x00, 0x00, 0x00}",
        "Buffer () {0x41, 0x00, 0x42, 0x00, 0x07, 0x00, 0x43, 0x00, 0x44, 0x00, 0x00, 0x00}",
        "Buffer () {0x41, 0x00, 0x42, 0x01, 0x43, 0x00, 0x44, 0x00, 0x00, 0x00}",
        "Buffer () {0x41, 0x00, 0x42, 0x00, 0x43, 0x00, 0x44, 0x00, 0x45, 0x00}",
        "Buffer () {0x41, 0x00, 0x42, 0x00, 0x43, 0x00, 0x44, 0x00, 0x00, 0x00, 0x00}",
    ] {
        assert_canonical(&format!("Name (_CID, {value})"));
    }
    assert_canonical("Name (_PLD, Package () {\n    Buffer () {0x02, 0x00}\n})");
    assert_canonical("Name (_CRS, Buffer (3) {0x79, 0x00})");
    assert_canonical(
        "Name (_STR, Buffer (0x0B) {0x41, 0x00, 0x42, 0x00, 0x43, 0x00, 0x44, 0x00, 0x00, 0x00})",
    );
    for [count, version, variant] in [
        ["", "0x0D", "0x91"],
        ["", "0x6D", "0x91"],
        ["", "0x4D", "0x51"],
        ["0x11", "0x4D", "0x91"],
    ] {
        let start = "0xD0, 0x37, 0xC9, 0xE5, 0x53, 0x35, 0x7A";
        let end = "0x17, 0xEA, 0x4D, 0x19, 0xC3, 0x43, 0x4D";
        assert_canonical(&format!(
            "Name (GUID, Buffer ({count}) {{{start}, {version}, {variant}, {end}}})"
        ));
    }
}
