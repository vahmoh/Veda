// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the error record serialization table.

use acpi::foundation::list::List;
use acpi::table::diagnosis::serialization::{
    ErrorSerialization, LogAttributes, SerializationAction, SerializationInstruction,
    SerializationStatus, SerializationStep,
};

use crate::{assert_table, codes, positions, seal, wire};

#[test]
fn the_table_counts_its_steps() {
    let steps = [
        SerializationStep {
            action: SerializationAction::GetOperationTimings,
            instruction: SerializationInstruction::MoveData,
            value: 5,
            ..SerializationStep::default()
        },
        SerializationStep {
            action: SerializationAction::Unknown(0x0C),
            instruction: SerializationInstruction::ReadRegister,
            mask: 6,
            ..SerializationStep::default()
        },
    ];
    let content = wire![
        48_u32,
        0_u32,
        2_u32,
        [0x10_u8, 0x12, 0, 0],
        [0_u8; 12],
        5_u64,
        0_u64,
        [0x0C_u8, 0, 0, 0],
        [0_u8; 12],
        0_u64,
        6_u64,
    ];
    let expected = ErrorSerialization {
        steps: List::new(&steps),
    };
    assert_table(&expected, &seal(*b"ERST", 1, &content));
}

#[test]
fn an_empty_table_still_has_its_fixed_part() {
    let bytes = seal(*b"ERST", 1, &wire![48_u32, 0_u32, 0_u32]);
    assert_table(&ErrorSerialization::default(), &bytes);
}

#[test]
fn statuses_have_names() {
    assert_eq!(
        SerializationStatus::from(4),
        SerializationStatus::RecordStoreEmpty
    );
    assert_eq!(
        SerializationStatus::from(9),
        SerializationStatus::Unknown(9)
    );
    assert_eq!(u8::from(SerializationStatus::Unknown(9)), 9);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        SerializationAction: u8 {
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
        SerializationInstruction: u8 {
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
        SerializationStatus: u8 {
            Success = 0,
            NotEnoughSpace = 1,
            HardwareUnavailable = 2,
            Failure = 3,
            RecordStoreEmpty = 4,
            RecordNotFound = 5,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        LogAttributes {
            is_persistent = 1,
            is_slow = 2,
        }
    }
}
