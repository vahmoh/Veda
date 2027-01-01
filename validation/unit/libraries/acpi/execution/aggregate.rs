// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of buffer and package construction, including sizes that disagree with the initializers.

use acpi::bytecode::assembly::{Buffer, Package};
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token::Local;

use crate::{
    Laboratory, climb, evaluate, give, method, name, outcomes, path, run_scorched, run_with, store,
};

#[test]
fn buffers_grow_to_fit_their_initializers() {
    outcomes! {
        Operation::Buffer.of((4_u64, Buffer(&[1, 2]))) => "Buffer([01, 02, 00, 00])",
        Operation::Buffer.of((1_u64, Buffer(&[1, 2]))) => "Buffer([01, 02])",
        Operation::Buffer.of((0_u64,)) => "Buffer([])",
        Operation::Buffer.of((u64::MAX,)) => "MemoryExhausted",
        Operation::Buffer.of((u64::from(u32::MAX),)) => "MemoryExhausted",
    }
}

#[test]
fn buffer_sizes_may_be_computed() {
    let body = (
        store(3_u64, Local(0)),
        give(Operation::Buffer.of((Operation::Add.of((Local(0), 1_u64)), Buffer(&[9])))),
    );
    assert_eq!(evaluate(body), "Buffer([09, 00, 00, 00])");
}

#[test]
fn packages_nest_and_pad() {
    outcomes! {
        Package((1_u64, "two", Buffer(&[3]), Package((4_u64, Package(()))))) =>
            "Package[0x1, \"two\", Buffer([03]), Package[0x4, Package[]]]",
        Operation::Package.of((3_u8, (1_u64,))) => "Package[0x1, Uninitialized, Uninitialized]",
        Operation::Package.of((1_u8, (1_u64, 2_u64))) => "Package[0x1]",
        Operation::VariablePackage.of((2_u64, (1_u64,))) => "Package[0x1, Uninitialized]",
        Operation::VariablePackage.of((u64::MAX,)) => "MemoryExhausted",
    }
}

#[test]
fn package_sizes_may_be_computed() {
    let body = (
        store(2_u64, Local(0)),
        give(Operation::VariablePackage.of((Local(0), (7_u64,)))),
    );
    assert_eq!(evaluate(body), "Package[0x7, Uninitialized]");
}

#[test]
fn elements_may_be_computed() {
    let terms = "Name (NUMB, 5)
        Name (TEXT, \"abc\")
        Name (DATA, Buffer () {1, 2})
        Name (PACK, Package () {NUMB + 1, \"two\", NUMB})
        CreateByteField (DATA, 1, PART)
        OperationRegion (REGI, SystemMemory, 0x1000, 8)
        Field (REGI, ByteAcc, NoLock, Preserve) {FLD0, 8}
        Method (NEXT, 1) {Return (Arg0 + 1)}";
    for (elements, expected) in [
        ("NUMB + 1, NUMB", "0x6, 0x5"),
        ("Local0, Arg0, Revision", "0x7, 0x0, 0x2"),
        ("NEXT (NUMB) + 1, NEXT (NEXT (1)) * 2", "0x7, 0x6"),
        ("DerefOf (PACK [1]), SizeOf (PACK)", "\"two\", 0x3"),
        ("DerefOf (PACK [0]), DerefOf (PACK [2])", "0x6, 0x5"),
        (
            "Package () {NUMB * 2}, Buffer (NUMB - 3) {}",
            "Package[0xA], Buffer([00, 00])",
        ),
        ("NUMB = 6, NUMB++, NUMB", "0x6, 0x7, 0x7"),
        ("DerefOf (RefOf (PART)), DerefOf (RefOf (FLD0))", "0x2, 0x0"),
        (
            "Concatenate (TEXT, \"d\"), ToHexString (31)",
            "\"abcd\", \"0x1F\"",
        ),
        (
            "PACK [1], RefOf (Local0)",
            "Reference(\"two\"), Reference(0x7)",
        ),
        ("1, NUMB / 0", ""),
    ] {
        let expected = if expected.is_empty() {
            "DivisionByZero".to_owned()
        } else {
            format!("Package[{expected}]")
        };
        let body = format!("Local0 = 7 Return (Package () {{{elements}}})");
        assert_eq!(run_with(terms, &body), expected, "{body}");
    }
    let body = "Return (Package (2) {NUMB + 1, NUMB + 2, NUMB++})";
    assert_eq!(run_with(terms, body), "Package[0x6, 0x7]");
    let body = "Local0 = Package (1) {1, NUMB++} Return (NUMB)";
    assert_eq!(run_with(terms, body), "0x6");
}

#[test]
fn computed_elements_belong_to_their_package() {
    let terms = "Name (DATA, Buffer () {1, 2}) Name (PACK, Package () {DATA, \"text\"})";
    let elements = "Local0, Local0, DerefOf (RefOf (DATA)), DerefOf (PACK [1])";
    let body = format!(
        "Local0 = DATA
        Local1 = Package () {{{elements}}}
        Sleep (1)
        DerefOf (Local1 [0]) [0] = 9
        DerefOf (Local1 [2]) [1] = 8
        DerefOf (Local1 [3]) [0] = 0x54
        Sleep (1)
        Return (Package () {{Local0, Local1, DerefOf (RefOf (DATA)), DerefOf (PACK [1])}})"
    );
    let expected = "Package[Buffer([01, 02]), \
        Package[Buffer([09, 02]), Buffer([01, 02]), Buffer([01, 08]), \"Text\"], \
        Buffer([01, 02]), \"text\"]";
    assert_eq!(run_with(terms, &body), expected);
    assert_eq!(run_scorched(terms, &body), expected);
}

#[test]
fn names_inside_packages_resolve_when_they_are_used() {
    let terms = (
        name("PACK", Package((path("LATE"), path("NONE")))),
        name("LATE", 5_u64),
        method("MAIN", 0, give(path("PACK"))),
        method(
            "SECO",
            0,
            give(Operation::Dereference.of((Operation::Index.of((path("PACK"), 1_u64)),))),
        ),
        method(
            "FIRS",
            0,
            give(Operation::Dereference.of((Operation::Index.of((path("PACK"), 0_u64)),))),
        ),
    );
    let mut laboratory = Laboratory::new(terms);
    assert_eq!(laboratory.call("MAIN", &[]), "Package[0x5, Uninitialized]");
    assert_eq!(laboratory.call("FIRS", &[]), "0x5");
    assert_eq!(laboratory.call("SECO", &[]), "UndefinedName");
}

#[test]
fn large_packages_use_the_variable_encoding() {
    let elements = vec![7_u8; 300];
    let outcome = evaluate((
        store(Package(elements.as_slice()), Local(0)),
        give(Operation::SizeOf.of((Local(0),))),
    ));
    assert_eq!(outcome, format!("{:#X}", 300));
}

#[test]
fn names_inside_packages_cost_their_search() {
    let search = climb("Local0 = Package () {ABCD}");
    assert!(search > climb("Local0 = Package () {5}") + 200);
}
