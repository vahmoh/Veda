// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the packed attributes: every byte value survives, and oversized parts are refused.

use acpi::bytecode::attribute::{
    AccessAttribute, AccessType, FieldFlags, MatchOperator, MethodFlags, UpdateRule,
};
use acpi::foundation::error::Error;

use crate::{codes, positions};

#[test]
fn every_byte_survives_the_round_trip() {
    for byte in 0..=u8::MAX {
        assert_eq!(MethodFlags::from_bits(byte).to_bits(), Ok(byte));
        assert_eq!(FieldFlags::from_bits(byte).to_bits(), Ok(byte & 0x7F));
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        AccessType: u8 {
            Any = 0,
            Byte = 1,
            Word = 2,
            DoubleWord = 3,
            QuadWord = 4,
            Buffer = 5,
        }
        UpdateRule: u8 {
            Preserve = 0,
            WriteAsOnes = 1,
            WriteAsZeros = 2,
        }
        AccessAttribute: u8 {
            Normal = 0x00,
            Quick = 0x02,
            SendReceive = 0x04,
            Byte = 0x06,
            Word = 0x08,
            Block = 0x0A,
            Bytes = 0x0B,
            ProcessCall = 0x0C,
            BlockProcessCall = 0x0D,
            RawBytes = 0x0E,
            RawProcessBytes = 0x0F,
        }
        MatchOperator: u8 {
            Always = 0,
            Equal = 1,
            LessOrEqual = 2,
            Less = 3,
            GreaterOrEqual = 4,
            Greater = 5,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        MethodFlags {
            arguments = 0..=2,
            is_serialized = 3,
            level = 4..=7,
        }
        FieldFlags {
            access = 0..=3,
            is_locked = 4,
            update = 5..=6,
        }
    }
}

#[test]
fn oversized_parts_are_refused() {
    let flags = MethodFlags {
        arguments: 8,
        ..MethodFlags::default()
    };
    assert_eq!(flags.to_bits(), Err(Error::ValueOutOfRange));
    let flags = FieldFlags {
        access: AccessType::Unknown(16),
        ..FieldFlags::default()
    };
    assert_eq!(flags.to_bits(), Err(Error::ValueOutOfRange));
}
