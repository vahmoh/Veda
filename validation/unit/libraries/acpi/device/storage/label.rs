// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of label storage: its size, reads that may fail and writes.

use acpi::bytecode::assembly::{Buffer, Package};
use acpi::device::storage::label::{LabelData, LabelOutcome, LabelStorage, PersistentModule};

use crate::{answers, codes, declares, name, recording};

#[test]
fn labels_are_stored_in_modules() {
    let storage = LabelStorage {
        outcome: LabelOutcome::Success,
        size: 0x2_0000,
        largest_transfer: 0x100,
    };
    answers! {
        PersistentModule,
        (
            name("_LSI", Package((0_u8, 0x2_0000_u32, 0x100_u16))),
            recording("_LSR", 2, Package((0_u8, Buffer(&[1, 2, 3])))),
            recording("_LSW", 3, 4_u8),
        ),
        label_storage() => storage,
        read_labels(0x10, 3) => LabelData {
            outcome: LabelOutcome::Success,
            data: Some(&[1, 2, 3]),
        }; "0x10, 0x3",
        write_labels(0x20, 2, &[7, 8]) => LabelOutcome::HardwareError;
            "0x20, 0x2, Buffer([07, 08])",
    }
    answers! {
        PersistentModule, recording("_LSR", 2, Package((2_u8, 0_u8))),
        read_labels(0, 0) => LabelData {
            outcome: LabelOutcome::InvalidArgument,
            data: None,
        }; "0x0, 0x0",
    }
    declares! {
        LabelStorage: storage,
    }
}

#[test]
fn every_name_has_its_code() {
    codes! {
        LabelOutcome: u32 {
            Success = 0,
            Failure = 1,
            InvalidArgument = 2,
            Locked = 3,
            HardwareError = 4,
        }
    }
}
