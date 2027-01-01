// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The error record serialization table (ERST), whose actions keep error records across resets.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::table::diagnosis::action::Step;
use crate::table::system::header::{Content, Description};

record! {
    pub struct ErrorSerialization<'data> in Content {
        _: u32 = 48,
        _: 4,
        let count: u32 = steps,
        steps: List<'data, SerializationStep>[count ..],
    }
}

impl<'data> Description<'data> for ErrorSerialization<'data> {
    const SIGNATURE: [u8; 4] = *b"ERST";
    const REVISION: u8 = 1;
}

pub type SerializationStep = Step<SerializationAction, SerializationInstruction>;

enumeration! {
    pub enum SerializationAction: u8 {
        BeginWrite = 0x00,
        BeginRead = 0x01,
        BeginClear = 0x02,
        EndOperation = 0x03,
        SetRecordOffset = 0x04,
        ExecuteOperation = 0x05,
        CheckBusyStatus = 0x06,
        GetCommandStatus = 0x07,
        GetRecordIdentifier = 0x08,
        SetRecordIdentifier = 0x09,
        GetRecordCount = 0x0A,
        BeginDummyWrite = 0x0B,
        GetLogAddress = 0x0D,
        GetLogLength = 0x0E,
        GetLogAttributes = 0x0F,
        GetOperationTimings = 0x10,
    }
}

enumeration! {
    pub enum SerializationInstruction: u8 {
        ReadRegister = 0x00,
        ReadRegisterValue = 0x01,
        WriteRegister = 0x02,
        WriteRegisterValue = 0x03,
        NoOperation = 0x04,
        LoadFirstVariable = 0x05,
        LoadSecondVariable = 0x06,
        StoreFirstVariable = 0x07,
        Add = 0x08,
        Subtract = 0x09,
        AddValue = 0x0A,
        SubtractValue = 0x0B,
        Stall = 0x0C,
        StallWhileTrue = 0x0D,
        SkipNextIfTrue = 0x0E,
        GoTo = 0x0F,
        SetSourceBase = 0x10,
        SetDestinationBase = 0x11,
        MoveData = 0x12,
    }
}

enumeration! {
    pub enum SerializationStatus: u8 {
        Success = 0,
        NotEnoughSpace = 1,
        HardwareUnavailable = 2,
        Failure = 3,
        RecordStoreEmpty = 4,
        RecordNotFound = 5,
    }
}

bits! {
    pub struct LogAttributes: u64 {
        is_persistent: bool = 1,
        is_slow: bool = 2,
    }
}
