// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of device specific functions: argument order, function sets and typed answers.

use acpi::bytecode::assembly::Buffer;
use acpi::bytecode::token::Token;
use acpi::device::Device;
use acpi::device::configuration::function::{FunctionInterface, FunctionSet};
use acpi::foundation::identifier::UniversallyUniqueIdentifier;
use acpi::machine::object::Object;

use crate::{Laboratory, declares, locate, recorded, recording};

const INTERFACE: FunctionInterface = FunctionInterface {
    identifier: UniversallyUniqueIdentifier::new(0xE5C9_37D0_3553_4D7A_9117_EA4D_19C3_434D),
    revision: 2,
};

#[test]
fn functions_receive_identifier_revision_index_and_package() {
    let mut laboratory = Laboratory::with_device(&recording("_DSM", 4, Token::Argument(2)));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let arguments = [Object::Integer(9), Object::from("text")];
    let answer = device.invoke::<u32>(&mut machine, host, &INTERFACE, 5, &arguments);
    assert_eq!(answer, Ok(Some(5)));
    assert_eq!(
        recorded(&machine),
        "Buffer([D0, 37, C9, E5, 53, 35, 7A, 4D, 91, 17, EA, 4D, 19, C3, 43, 4D]), 0x2, 0x5, \
         Package[0x9, \"text\"]"
    );
    let other = Device::new(locate(&machine, "DEV1"));
    let answer = other.invoke::<u32>(&mut machine, host, &INTERFACE, 5, &[]);
    assert_eq!(answer, Ok(None));
}

#[test]
fn function_zero_lists_the_others() {
    let mut laboratory = Laboratory::with_device(&recording("_DSM", 4, Buffer(&[0x05, 0x80])));
    let (mut machine, host) = laboratory.boot();
    let device = Device::new(locate(&machine, "DEV0"));
    let functions = device
        .functions(&mut machine, host, &INTERFACE)
        .unwrap()
        .unwrap();
    let supported: Vec<_> = (0..40)
        .filter(|function| functions.contains(*function))
        .collect();
    assert_eq!(supported, [0, 2, 15]);
    assert!(recorded(&machine).ends_with("0x2, 0x0, Package[]"));
}

#[test]
fn function_sets_may_be_numbers() {
    let set = Object::Integer(1 << 63 | 1 << 8)
        .read::<FunctionSet<'_>>()
        .unwrap();
    let supported: Vec<_> = (0..200)
        .filter(|function| set.contains(*function))
        .collect();
    assert_eq!(supported, [8, 63]);
    assert!(!set.contains(u32::MAX));
    assert!(!FunctionSet::Bytes(&[0xFF; 4]).contains(u32::MAX));
    declares! {
        FunctionSet<'_>: set,
        FunctionSet<'_>: FunctionSet::Bytes(&[1, 2]),
    }
}
