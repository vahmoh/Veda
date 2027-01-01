// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests that constants are folded exactly where the language demands them, and nowhere else.

use acpi::bytecode::assembly::{Buffer, Package};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;

use crate::{assemble, name, path, rewrite, seal, store, translate, translations};

#[test]
fn data_is_folded_and_code_is_not() {
    translations! {
        "Name (DATA, 2 + 3 * 4)" => name("DATA", 14_u8),
        "Name (DATA, Package () {1 << 8, !0, ~0})" => name("DATA", Package((0x100_u16, u64::MAX, u64::MAX))),
        "Name (DATA, Package () {Buffer (1 + 1) {}})" => {
            name("DATA", Package((Operation::Buffer.of((2_u8, ())),)))
        },
        "Return (2 + 3)" => Operation::Return.of((Operation::Add.of((2_u8, 3_u8, ())),)),
        "Return (Buffer (2 + 3) {1 + 1})" => {
            let size = Operation::Add.of((2_u8, 3_u8, ()));
            Operation::Return.of((Operation::Buffer.of((size, &[2_u8][..])),))
        },
        "Return (Package () {Buffer (2 + 3) {}})" => {
            Operation::Return.of((Package((Operation::Buffer.of((5_u8, ())),)),))
        },
        "Return (Package (2 + 3) {})" => {
            let count = Operation::Add.of((2_u8, 3_u8, ()));
            Operation::Return.of((Operation::VariablePackage.of((count, ())),))
        },
        "Name (DATA, 5 / 2)" => name("DATA", 2_u8),
        "Name (DATA, 5 / 0)" => name("DATA", Operation::Divide.of((5_u8, 0_u8, (), ()))),
        "Name (DATA, 1 + ABCD)" => name("DATA", Operation::Add.of((1_u8, path("ABCD"), ()))),
        "OperationRegion (REG0, 1 + 1, 1 + 1, 4)" => {
            let sum = Operation::Add.of((1_u8, 1_u8, ()));
            Operation::OperationRegion.of((path("REG0"), 2_u8, sum, 4_u8))
        },
    }
}

#[test]
fn assignments_only_absorb_what_was_meant_for_them() {
    let place = Token::Local(0);
    translations! {
        "Name (DATA, Local0 = 1 + 2)" => {
            name("DATA", Operation::Add.of((1_u8, 2_u8, place)))
        },
        "Name (DATA, Local0 = (1 + 2))" => name("DATA", store(3_u8, place)),
        "Name (DATA, Local0 = Add (1, 2))" => name("DATA", store(3_u8, place)),
        "Name (DATA, Store (1 + 2, Local0))" => name("DATA", store(3_u8, place)),
        "Name (DATA, Local0 = 3 > 2)" => name("DATA", store(u64::MAX, place)),
    }
}

#[test]
fn old_root_tables_compute_with_half_the_width() {
    let fold = |signature: &str, revision: u8| {
        let source = format!(
            "DefinitionBlock (\"\", \"{signature}\", {revision}, \"\", \"\", 0) {{Name (DATA, 0xFFFFFFFF + 1)}}"
        );
        translate(&source).unwrap()[36..].to_vec()
    };
    let wide = assemble(name("DATA", 0x1_0000_0000_u64));
    assert_eq!(fold("DSDT", 1), assemble(name("DATA", 0_u8)));
    assert_eq!(fold("DSDT", 2), wide);
    assert_eq!(fold("SSDT", 1), wide);
}

#[test]
fn machine_code_is_folded_the_same_way() {
    let sum = || Operation::Add.of((0xFFFF_FFFF_u32, 2_u8, ()));
    let terms = (
        name("DATA", sum()),
        name("PACK", Package((Operation::Buffer.of((sum(), ())),))),
        Operation::Return.of((sum(),)),
        Operation::Return.of((Package((Operation::Buffer.of((sum(), ())),)),)),
        Operation::Return.of((Operation::VariablePackage.of((sum(), ())),)),
    );
    for (revision, value) in [(1, 1_u64), (2, 0x1_0000_0001)] {
        let table = seal(*b"DSDT", revision, &assemble(&terms));
        let expected = assemble((
            name("DATA", value),
            name("PACK", Package((Operation::Buffer.of((value, ())),))),
            Operation::Return.of((sum(),)),
            Operation::Return.of((Package((Operation::Buffer.of((value, ())),)),)),
            Operation::Return.of((Operation::VariablePackage.of((sum(), ())),)),
        ));
        assert_eq!(rewrite(&table, &()).unwrap()[36..], expected);
    }
}

#[test]
fn constant_targets_receive_nothing() {
    let expected = assemble(name("DATA", 7_u8));
    for target in [
        &[0x00][..],
        &[0x0A, 0x00],
        &[0x0B, 0, 0],
        &[0x0A, 0x09],
        &[0xFF],
    ] {
        for sum in [&[0x72, 0x0A, 5, 0x0A, 2][..], &[0x74, 0x0A, 9, 0x0A, 2]] {
            let code = [b"\x08DATA", sum, target].concat();
            let table = seal(*b"DSDT", 2, &code);
            assert_eq!(rewrite(&table, &()).unwrap()[36..], expected, "{target:?}");
        }
    }
}

#[test]
fn short_packages_have_the_short_form() {
    let long = |count: u64| {
        let elements = Operation::VariablePackage.of((count, ()));
        seal(*b"DSDT", 2, &assemble(name("PACK", elements)))
    };
    let short = assemble(name("PACK", Operation::Package.of((255_u8, ()))));
    assert_eq!(rewrite(&long(255), &()).unwrap()[36..], short);
    assert_eq!(rewrite(&long(256), &()).unwrap(), long(256));
    translations! {
        "Return (Package () {Buffer () {1}})" => {
            Operation::Return.of((Package((Buffer(&[1]),)),))
        },
    }
}
