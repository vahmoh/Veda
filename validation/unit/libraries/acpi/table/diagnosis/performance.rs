// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the firmware performance data table and of the tables behind it.

use acpi::foundation::error::Error;
use acpi::foundation::identifier::UniversallyUniqueIdentifier;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::diagnosis::performance::{
    BOOT_SIGNATURE, BootTimes, FirmwarePerformance, MicrocontrollerPerformance, PerformanceAddress,
    PerformanceEvent, PerformancePointer, PerformanceRecord, PerformanceTable, ResumeTimes,
    SLEEP_SIGNATURE, SuspendTimes, TimestampDelta,
};

use crate::{assert_encoding, assert_round_trip, assert_table, seal, wire};

#[test]
fn the_table_points_to_the_records() {
    let pointers = [
        PerformancePointer::Boot(PerformanceAddress {
            revision: 1,
            address: 0x1000,
        }),
        PerformancePointer::Sleep(PerformanceAddress {
            revision: 1,
            address: 0x2000,
        }),
        PerformancePointer::Microcontroller(PerformanceAddress {
            revision: 1,
            address: 0x3000,
        }),
        PerformancePointer::TimestampDelta(TimestampDelta {
            revision: 1,
            domain: 4,
            nanoseconds: 5,
        }),
    ];
    let content = wire![
        [0_u8, 0, 16, 1],
        0_u32,
        0x1000_u64,
        [1_u8, 0, 16, 1],
        0_u32,
        0x2000_u64,
        [2_u8, 0, 16, 1],
        0_u32,
        0x3000_u64,
        [3_u8, 0, 24, 1],
        0_u32,
        4_u64,
        5_u64,
    ];
    let expected = FirmwarePerformance {
        pointers: List::new(&pointers),
    };
    assert_table(&expected, &seal(*b"FPDT", 1, &content));
}

#[test]
fn records_have_their_latest_revision() {
    let revisions = [
        PerformanceAddress::default().revision,
        TimestampDelta::default().revision,
        ResumeTimes::default().revision,
        SuspendTimes::default().revision,
        BootTimes::default().revision,
        PerformanceEvent::default().revision,
    ];
    assert_eq!(revisions, [1, 1, 1, 1, 2, 1]);
}

#[test]
fn boot_times_fill_one_record() {
    let records = [PerformanceRecord::Boot(BootTimes {
        revision: 2,
        reset_end_nanoseconds: 1,
        loader_load_nanoseconds: 2,
        loader_start_nanoseconds: 3,
        exit_entry_nanoseconds: 4,
        exit_return_nanoseconds: 5,
    })];
    let table = PerformanceTable {
        signature: BOOT_SIGNATURE,
        records: List::new(&records),
    };
    let bytes = wire![
        b"FBPT",
        56_u32,
        [2_u8, 0, 48, 2],
        0_u32,
        1_u64,
        2_u64,
        3_u64,
        4_u64,
        5_u64,
    ];
    assert_encoding(&table, &bytes);
}

#[test]
fn sleep_times_fill_two_records() {
    let records = [
        PerformanceRecord::Resume(ResumeTimes {
            revision: 1,
            count: 2,
            full_nanoseconds: 3,
            average_nanoseconds: 4,
        }),
        PerformanceRecord::Suspend(SuspendTimes {
            revision: 1,
            start_nanoseconds: 5,
            end_nanoseconds: 6,
        }),
        PerformanceRecord::Unknown {
            kind: 0x1000,
            data: &[0, 0x10, 5, 1, 0xEE],
        },
    ];
    let table = PerformanceTable {
        signature: SLEEP_SIGNATURE,
        records: List::new(&records),
    };
    let bytes = wire![
        b"S3PT",
        57_u32,
        [0_u8, 0, 24, 1],
        2_u32,
        3_u64,
        4_u64,
        [1_u8, 0, 20, 1],
        5_u64,
        6_u64,
        [0_u8, 0x10, 5, 1, 0xEE],
    ];
    assert_encoding(&table, &bytes);
}

#[test]
fn microcontrollers_record_named_events_in_reserved_space() {
    let mut padded_name = [0; 24];
    padded_name[..8].copy_from_slice(b"TRAINING");
    let event = PerformanceEvent {
        revision: 1,
        controller: 2,
        domain: 3,
        nanoseconds: 4,
        identifier: UniversallyUniqueIdentifier::from_bytes([5; 16]),
        padded_name: &padded_name,
    };
    assert_eq!(event.name(), "TRAINING");
    let records = [PerformanceRecord::Event(event)];
    let expected = MicrocontrollerPerformance {
        controller: 6,
        domain: 7,
        records: List::new(&records),
    };
    let content = |length: u32| {
        wire![
            b"MBPT",
            length,
            6_u64,
            7_u64,
            [4_u8, 0, 68, 1],
            2_u64,
            3_u64,
            4_u64,
            [5_u8; 16],
            padded_name,
        ]
    };
    assert_encoding(&expected, &content(92));
    let spacious = wire![content(100), 0_u64];
    let table: MicrocontrollerPerformance<'_> = assert_round_trip(&spacious);
    assert_eq!(table, expected);
    assert_eq!(
        Reader::new(b"FBPT\x18\0\0\0................").read::<MicrocontrollerPerformance<'_>>(),
        Err(Error::SignatureMismatch)
    );
}
