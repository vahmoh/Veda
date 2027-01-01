// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the platform binary table.

use acpi::foundation::text::WideText;
use acpi::table::firmware::program::{PlatformProgram, ProgramKind, ProgramLayout};

use crate::{assert_table, seal, wire};

#[test]
fn programs_have_arguments() {
    let expected = PlatformProgram {
        length: 0x1000,
        address: 0x7000_0000,
        layout: ProgramLayout::SingleImage,
        kind: ProgramKind::NativeApplication,
        arguments: WideText::new(b"-\0x\0\0\0"),
    };
    assert_eq!(expected.arguments, "-x");
    let content = wire![0x1000_u32, 0x7000_0000_u64, [1_u8, 1], 6_u16, b"-\0x\0\0\0",];
    assert_table(&expected, &seal(*b"WPBT", 1, &content));
}
