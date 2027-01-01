// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `kernel::firmware::sleep`.

use std::vec::Vec;

use acpi::bytecode::assembly::{Package, Term};
use acpi::bytecode::operation::Argument;
use acpi::foundation::writer::Writer;

use super::*;

/// The AML of `term`.
fn aml(term: impl Term) -> Vec<u8> {
    let mut memory = [0; 256];
    let mut writer = Writer::new(&mut memory);
    term.assemble(Argument::Terms, &mut writer).unwrap();
    writer.finish().to_vec()
}

#[test]
fn every_encoding_of_the_sleep_types() {
    // Name (\_S5, Package (0x04) { 0x05, 0x05, Zero, Zero }), as compilers
    // write it, at the top of a DSDT.
    let bytes = aml(Operation::Name.of(("\\_S5", Package((5_u8, 5_u8, 0_u8, 0_u8)))));
    assert_eq!(bytes, *b"\x08\\_S5_\x12\x08\x04\x0A\x05\x0A\x05\x00\x00");
    assert_eq!(soft_off(&bytes), Some((5, 5)));
    // Rooted or not, after other code that names it, with Zero, One, words,
    // double words and quadruple words.
    let prepare = Operation::Method.of(("_PTS", 1_u8, Operation::Return.of((Path::parse("\\_S5").unwrap(),))));
    let word = *b"\x08_S5_\x12\x06\x02\x0B\x07\x00\x01";
    let words = [aml(prepare), word.to_vec()].concat();
    assert_eq!(soft_off(&words), Some((7, 1)));
    let longer = *b"\x08_S5_\x12\x10\x02\x0C\x06\x00\x00\x00\x0E\x03\x00\x00\x00\x00\x00\x00\x00";
    assert_eq!(soft_off(&longer), Some((6, 3)));
    let nested = Operation::Scope.of(("\\", Operation::Name.of(("_S5", Package((0x100_u16, 0_u8))))));
    assert_eq!(soft_off(&aml(nested)), Some((0x100, 0)));
    // One element.
    assert_eq!(soft_off(&aml(Operation::Name.of(("_S5", Package((7_u8,)))))), Some((7, 0)));
}

#[test]
fn what_defines_no_sleep_types() {
    // Another state; a reference alone; elements that are no constants; no
    // elements; a value that is no package.
    assert_eq!(soft_off(&aml(Operation::Name.of(("_S3", Package((1_u8, 1_u8)))))), None);
    let path = |text| Path::parse(text).unwrap();
    assert_eq!(soft_off(&aml(Operation::Method.of(("_PTS", 1_u8, Operation::Return.of((path("\\_S5"),)))))), None);
    assert_eq!(soft_off(&aml(Operation::Name.of(("_S5", Package((path("SLPA"), path("SLPB"))))))), None);
    assert_eq!(soft_off(&aml(Operation::Name.of(("_S5", Package(()))))), None);
    assert_eq!(soft_off(&aml(Operation::Name.of(("_S5", 5_u8)))), None);
    // One cut short, wherever it is.
    let whole = aml(Operation::Name.of(("\\_S5", Package((5_u8, 5_u8, 0_u8, 0_u8)))));
    for length in 0..whole.len() {
        assert_eq!(soft_off(&whole[..length]), None, "{length} bytes");
    }
}
