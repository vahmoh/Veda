// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of declarative records: gaps, optional tails, counts, offsets and lengths of their own.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::foundation::text::Text;
use acpi::foundation::writer::Writer;
use acpi::resource::clock::{ClockInput, ClockMode};
use acpi::resource::source::Source;
use acpi::table::device::secure::SecureExpressDevice;
use acpi::table::diagnosis::console::ConsoleNaming;
use acpi::table::diagnosis::performance::PerformanceTable;
use acpi::table::diagnosis::polling::ErrorPolling;
use acpi::table::diagnosis::port::DebugDevice;
use acpi::table::diagnosis::trigger::DebugTriggers;
use acpi::table::firmware::internet::{InternetBoot, InternetConnection, InternetTarget};
use acpi::table::processor::capability::InstructionSet;

use crate::{assert_encoding, encode, refuse, wire};

#[test]
fn defaults_follow_the_definition() {
    assert_eq!(ClockInput::default().revision, 1);
    assert_eq!(ClockInput::default().mode, ClockMode::default());
    assert!(PerformanceTable::default().records.is_empty());
}

#[test]
fn gaps_are_zero_when_written_and_ignored_when_read() {
    assert_eq!(encode(&ErrorPolling::default()), [0; 8]);
    let polling: ErrorPolling<'_> = Reader::new(&[0xFF; 8]).read().unwrap();
    assert_eq!(polling, ErrorPolling::default());
    let polling: ErrorPolling<'_> = Reader::new(&[]).read().unwrap();
    assert_eq!(polling, ErrorPolling::default());
    assert!(Reader::new(&[0; 7]).read::<ErrorPolling<'_>>().is_err());
}

#[test]
fn padding_counts_from_the_start_of_the_record() {
    let set = InstructionSet {
        extensions: Text::from("rv64"),
        ..InstructionSet::default()
    };
    let bytes = encode(&set);
    assert_eq!(bytes[8..], *b"rv64\0\0");
    let crowded = wire![0xAA_u8, bytes, 0xBB_u8];
    let mut reader = Reader::new(&crowded);
    reader.skip(1).unwrap();
    assert_eq!(reader.read(), Ok(set));
    assert_eq!(reader.remaining(), [0xBB]);
    let mut memory = [0xFF; 40];
    let mut writer = Writer::new(&mut memory);
    writer.append(&[0xAA]).unwrap();
    writer.write(&set).unwrap();
    writer.write(&set).unwrap();
    assert_eq!(writer.finish(), wire![0xAA_u8, bytes, bytes]);
    let mut reader = Reader::new(&bytes[..13]);
    assert_eq!(reader.read(), Ok(set));
    assert!(reader.is_empty());
}

#[test]
fn records_with_a_heap_use_up_their_table() {
    let connections = [InternetConnection::default(); 2];
    let boot = InternetBoot {
        connections: List::new(&connections),
        ..InternetBoot::default()
    };
    let mut memory = [0; 200];
    let mut writer = Writer::new(&mut memory);
    writer.fill(0, 36).unwrap();
    writer.write(&boot).unwrap();
    writer.append(b"heap").unwrap();
    let mut reader = Reader::at(&writer.finish()[36..], 36);
    assert_eq!(reader.read(), Ok(boot));
    assert!(reader.is_empty());
}

#[test]
fn an_absent_tail_writes_nothing() {
    let clock = ClockInput {
        source: None,
        ..ClockInput::default()
    };
    let sourced = ClockInput {
        source: Some(Source {
            index: 1,
            path: Some(Text::from("CLK0")),
        }),
        ..clock
    };
    assert_eq!(encode(&sourced).len(), encode(&clock).len() + 6);
}

#[test]
fn offsets_may_point_anywhere_behind_the_origin() {
    let naming = ConsoleNaming {
        precise_rate: 9600,
        device: Text::from("AB"),
    };
    assert_encoding(&naming, &wire![9600_u32, 3_u16, 88_u16, b"AB\0"]);
    let distant = wire![9600_u32, 3_u16, 90_u16, b"..AB\0"];
    assert_eq!(Reader::new(&distant).read(), Ok(naming));
    let unfinished = wire![9600_u32, 2_u16, 88_u16, b"ABCD"];
    assert_eq!(Reader::new(&unfinished).read(), Ok(naming));
    for offset in [79_u16, 91, u16::MAX] {
        let bytes = wire![9600_u32, 3_u16, offset, b"AB\0"];
        assert!(Reader::new(&bytes).read::<ConsoleNaming<'_>>().is_err());
    }
    let nowhere = wire![9600_u32, 3_u16, 0_u16, b"AB\0"];
    assert!(Reader::new(&nowhere).read::<ConsoleNaming<'_>>().is_err());
}

#[test]
fn what_is_absent_needs_no_place() {
    let displace = |mut bytes: Vec<u8>, offsets: &[usize]| {
        for offset in offsets {
            bytes[*offset..offset + 2].fill(0xFF);
        }
        bytes
    };
    let bytes = displace(encode(&DebugDevice::default()), &[10, 18, 20]);
    assert_eq!(Reader::new(&bytes).read(), Ok(DebugDevice::default()));
    let bytes = displace(vec![0; 8], &[6]);
    assert_eq!(Reader::new(&bytes).read(), Ok(ConsoleNaming::default()));
    let bytes = displace(encode(&DebugTriggers::default()), &[4, 6]);
    assert_eq!(Reader::new(&bytes).read(), Ok(DebugTriggers::default()));
    let bytes = displace(encode(&SecureExpressDevice::default()), &[8, 12]);
    let device = Reader::new(&bytes).read();
    assert_eq!(device, Ok(SecureExpressDevice::default()));
    let bytes = encode(&InternetTarget::default());
    let end = bytes.len();
    let bytes = displace(bytes, &[end - 18, end - 14, end - 10, end - 6, end - 2]);
    let target = Reader::at(&bytes, 36).read();
    assert_eq!(target, Ok(InternetTarget::default()));
}

#[test]
fn spans_protect_their_neighbors() {
    let device = DebugDevice {
        name: Text::from("."),
        ..DebugDevice::default()
    };
    let first = encode(&device);
    let bytes = wire![first, first];
    let mut damaged = bytes.clone();
    damaged[4] = 0xFF;
    let mut devices = List::<DebugDevice<'_>>::from_reader(&Reader::new(&damaged)).iter();
    assert!(devices.next().unwrap().is_err());
    assert_eq!(devices.next(), Some(Ok(device)));
    assert_eq!(devices.next(), None);
    let mut endless = bytes;
    endless[1..3].copy_from_slice(&2_u16.to_le_bytes());
    let mut devices = List::<DebugDevice<'_>>::from_reader(&Reader::new(&endless)).iter();
    assert_eq!(
        devices.next(),
        Some(Err(Error::InvalidStructure { position: 0 }))
    );
    assert_eq!(devices.next(), None);
}

#[test]
fn a_length_that_overflows_its_field_is_refused() {
    let data = vec![1; 0x1_0000];
    let device = DebugDevice {
        data: &data[..0xFFFF],
        ..DebugDevice::default()
    };
    assert_eq!(refuse(&device), Error::ValueOutOfRange);
    let device = DebugDevice {
        data: &data,
        ..DebugDevice::default()
    };
    assert_eq!(refuse(&device), Error::ValueOutOfRange);
}
