// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Packed attributes of declarations: method and field flags, access protocols, match operators.

use crate::foundation::bits::{bits, enumeration};

bits! {
    pub struct MethodFlags: u8 {
        arguments: u8 = 0..=2,
        is_serialized: bool = 3,
        level: u8 = 4..=7,
    }
}

bits! {
    pub struct FieldFlags: u8 {
        access: AccessType = 0..=3,
        is_locked: bool = 4,
        update: UpdateRule = 5..=6,
    }
}

enumeration! {
    pub enum AccessType: u8 {
        Any = 0,
        Byte = 1,
        Word = 2,
        DoubleWord = 3,
        QuadWord = 4,
        Buffer = 5,
    }
}

enumeration! {
    pub enum UpdateRule: u8 {
        Preserve = 0,
        WriteAsOnes = 1,
        WriteAsZeros = 2,
    }
}

enumeration! {
    pub enum AccessAttribute: u8 {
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
}

enumeration! {
    pub enum MatchOperator: u8 {
        Always = 0,
        Equal = 1,
        LessOrEqual = 2,
        Less = 3,
        GreaterOrEqual = 4,
        Greater = 5,
    }
}
