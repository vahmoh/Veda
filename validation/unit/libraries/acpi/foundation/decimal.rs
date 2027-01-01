// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of binary coded decimal numbers, digit by digit.

use acpi::bytecode::operation::Operation;
use acpi::foundation::decimal::CodedDecimal;
use acpi::foundation::error::Error;

use crate::{assert_encoding, evaluate, give};

#[test]
fn every_byte_is_a_number_or_an_error() {
    for bits in 0..=u8::MAX {
        let coded = CodedDecimal::from_bits(bits);
        assert_eq!(coded.to_bits(), bits);
        assert_encoding(&coded, &[bits]);
        let value = format!("{bits:x}").parse::<u8>();
        assert_eq!(coded.value().ok(), value.clone().ok());
        if let Ok(value) = value {
            assert_eq!(CodedDecimal::new(value), Ok(coded));
        } else {
            assert_eq!(coded.value(), Err(Error::ValueOutOfRange));
        }
    }
    for value in 100..=u8::MAX {
        assert_eq!(CodedDecimal::new(value), Err(Error::ValueOutOfRange));
    }
}

#[test]
fn programs_convert_every_digit() {
    let decode = |coded: u64| evaluate(give(Operation::FromBinaryCodedDecimal.of((coded,))));
    let encode = |value: u64| evaluate(give(Operation::ToBinaryCodedDecimal.of((value,))));
    let mut value = 0_u64;
    for digit in 1..=16_u64 {
        value = value * 10 + digit % 10;
        let coded = u64::from_str_radix(&value.to_string(), 16).unwrap();
        assert_eq!(decode(coded), format!("0x{value:X}"));
        assert_eq!(encode(value), format!("0x{coded:X}"));
    }
    assert_eq!(decode(0xA), "ValueOutOfRange");
    assert_eq!(encode(10_000_000_000_000_000), "ValueOutOfRange");
}
