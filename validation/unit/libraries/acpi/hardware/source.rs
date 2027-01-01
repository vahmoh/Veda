// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the error sources that report through memory: the order of steps, and lies.

use acpi::foundation::address::{AddressSpace, GenericAddress};
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::hardware::source::{BootErrors, ErrorReporter};
use acpi::table::diagnosis::record::BootErrorRecord;
use acpi::table::diagnosis::source::{
    AcknowledgedGenericSource, ErrorSource, GenericSource, NonMaskableInterrupt,
};
use acpi::table::diagnosis::status::{ErrorSection, ErrorSeverity, ErrorStatus};

use crate::encode;
use crate::hardware::fixed::address;
use crate::machine::host::{Gremlin, Simulator};

const POINTER: u64 = 0x1000;
const REPORT: u64 = 0x2000;
const ACKNOWLEDGEMENT: u64 = 0x3000;

fn source() -> GenericSource {
    GenericSource {
        status_address: address(AddressSpace::SystemMemory, 64, POINTER),
        status_length: 0x200,
        ..GenericSource::default()
    }
}

fn acknowledged_source() -> AcknowledgedGenericSource {
    AcknowledgedGenericSource {
        source: source(),
        acknowledgement: address(AddressSpace::SystemMemory, 32, ACKNOWLEDGEMENT),
        preserved_bits: 0xFFFF_FFF0,
        written_bits: 0x5,
    }
}

fn status<'data>(sections: &'data [ErrorSection<'data>]) -> ErrorStatus<'data> {
    ErrorStatus {
        has_correctable: true,
        severity: ErrorSeverity::Corrected,
        sections: List::new(sections),
        raw_data: b"raw",
        ..ErrorStatus::default()
    }
}

fn section(data: &[u8]) -> ErrorSection<'_> {
    ErrorSection {
        revision: 0x0201,
        data,
        ..ErrorSection::default()
    }
}

fn host(reports: &[u8]) -> Simulator {
    let mut host = Simulator {
        is_recording: true,
        ..Simulator::default()
    };
    host.store(POINTER, &REPORT.to_le_bytes());
    host.store(REPORT, reports);
    host.store(ACKNOWLEDGEMENT, &[0xAA; 8]);
    host
}

fn writes(host: &Simulator) -> Vec<&str> {
    host.journal
        .iter()
        .filter(|entry| entry.starts_with("write"))
        .map(String::as_str)
        .collect()
}

#[test]
fn findings_are_copied_then_cleared_then_acknowledged() {
    let sections = [section(b"first"), section(b"second")];
    let expected = status(&sections);
    let bytes = encode(&expected);
    let mut host = host(&bytes);
    let source = ErrorSource::AcknowledgedGeneric(acknowledged_source());
    let reporter = ErrorReporter::new(&source).unwrap();
    assert_eq!(reporter.capacity(), 0x200);
    let mut memory = [0xEE; 0x200];
    let taken = reporter.take(&mut host, &mut memory).unwrap();
    assert_eq!(taken, Some(expected));
    assert_eq!(
        writes(&host),
        [
            "write Memory { address: 8192 } DoubleWord = 0x0",
            "write Memory { address: 12288 } DoubleWord = 0xAAAAAAA5",
        ]
    );
    let cleared = host.load(REPORT, u64::try_from(bytes.len()).unwrap());
    assert_eq!(cleared[4..], bytes[4..]);
    let last_read = "read Memory { address: 12288 } DoubleWord = 0xAAAAAAAA";
    let position = host.journal.iter().position(|entry| entry == last_read);
    assert_eq!(position, Some(host.journal.len() - 2));
    host.journal.clear();
    assert_eq!(reporter.take(&mut host, &mut memory), Ok(None));
    assert_eq!(writes(&host), [""; 0]);
}

#[test]
fn older_sources_need_no_acknowledgement() {
    let expected = status(&[]);
    for source in [
        ErrorSource::Generic(source()),
        ErrorSource::AcknowledgedGeneric(AcknowledgedGenericSource {
            acknowledgement: GenericAddress::ABSENT,
            ..acknowledged_source()
        }),
    ] {
        let mut host = host(&encode(&expected));
        let reporter = ErrorReporter::new(&source).unwrap();
        let mut memory = [0; 64];
        let taken = reporter.take(&mut host, &mut memory);
        assert_eq!(taken, Ok(Some(expected)));
        assert_eq!(writes(&host).len(), 1);
    }
}

#[test]
fn silence_is_left_alone() {
    let source = ErrorSource::AcknowledgedGeneric(acknowledged_source());
    let reporter = ErrorReporter::new(&source).unwrap();
    let mut host = host(&[0, 0, 0, 0, 9, 9, 9, 9]);
    let mut memory = [0; 64];
    assert_eq!(reporter.take(&mut host, &mut memory), Ok(None));
    host.store(0, &encode(&status(&[])));
    host.store(REPORT, &encode(&status(&[])));
    host.store(POINTER, &[0; 8]);
    assert_eq!(reporter.take(&mut host, &mut memory), Ok(None));
    assert_eq!(writes(&host), [""; 0]);
}

#[test]
fn findings_wait_for_enough_memory() {
    let sections = [section(b"evidence")];
    let expected = status(&sections);
    let bytes = encode(&expected);
    let mut host = host(&bytes);
    let source = ErrorSource::AcknowledgedGeneric(acknowledged_source());
    let reporter = ErrorReporter::new(&source).unwrap();
    let mut memory = vec![0; bytes.len()];
    let (_, short) = memory.split_first_mut().unwrap();
    let outcome = reporter.take(&mut host, short);
    assert_eq!(outcome, Err(Error::InsufficientSpace));
    assert_eq!(writes(&host), [""; 0]);
    let taken = reporter.take(&mut host, &mut memory);
    assert_eq!(taken, Ok(Some(expected)));
}

#[test]
fn reports_beyond_their_memory_are_discarded() {
    let source = ErrorSource::AcknowledgedGeneric(acknowledged_source());
    let reporter = ErrorReporter::new(&source).unwrap();
    for (position, length) in [(12, 0x1ED_u32), (12, u32::MAX), (8, 0x201), (8, u32::MAX)] {
        let mut bytes = encode(&status(&[]));
        bytes[position..position + 4].copy_from_slice(&length.to_le_bytes());
        bytes[4..8].copy_from_slice(&0_u32.to_le_bytes());
        let mut host = host(&bytes);
        let mut memory = [0; 0x400];
        let outcome = reporter.take(&mut host, &mut memory);
        assert_eq!(outcome, Err(Error::UnexpectedEnd { position: 0 }));
        assert_eq!(writes(&host).len(), 2, "{position} {length}");
        assert_eq!(reporter.take(&mut host, &mut []), Ok(None));
    }
    let mut host = host(&encode(&status(&[])));
    host.store(REPORT + 12, &0x1EC_u32.to_le_bytes());
    let mut memory = [0; 0x200];
    let outcome = reporter.take(&mut host, &mut memory);
    assert!(matches!(outcome, Ok(Some(_))));
}

#[test]
fn absent_raw_data_lies_nowhere() {
    let expected = ErrorStatus {
        raw_data: b"",
        ..status(&[])
    };
    let mut bytes = encode(&expected);
    bytes[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut host = host(&bytes);
    let reporter = ErrorReporter::new(&ErrorSource::Generic(source())).unwrap();
    let mut memory = [0; 20];
    let taken = reporter.take(&mut host, &mut memory);
    assert_eq!(taken, Ok(Some(expected)));
}

#[test]
fn only_generic_sources_report_through_memory() {
    let nowhere = GenericSource {
        status_address: GenericAddress::ABSENT,
        ..source()
    };
    for source in [
        ErrorSource::NonMaskableInterrupt(NonMaskableInterrupt::default()),
        ErrorSource::Generic(nowhere),
        ErrorSource::AcknowledgedGeneric(AcknowledgedGenericSource {
            source: nowhere,
            ..acknowledged_source()
        }),
    ] {
        let outcome = ErrorReporter::new(&source);
        assert_eq!(outcome.unwrap_err(), Error::Unsupported);
    }
}

#[test]
fn tiny_reports_say_nothing() {
    let reporter = |status_length| {
        let source = GenericSource {
            status_length,
            ..source()
        };
        ErrorReporter::new(&ErrorSource::Generic(source)).unwrap()
    };
    let shortest = ErrorStatus {
        raw_data: b"",
        ..status(&[])
    };
    let mut host = host(&encode(&shortest));
    assert_eq!(reporter(19).take(&mut host, &mut [0; 64]), Ok(None));
    assert_eq!(host.journal.len(), 1);
    let mut memory = [0; 20];
    let taken = reporter(20).take(&mut host, &mut memory);
    assert_eq!(taken, Ok(Some(shortest)));
}

#[test]
fn unreachable_reports_are_errors() {
    let source = ErrorSource::Generic(source());
    let reporter = ErrorReporter::new(&source).unwrap();
    let mut host = host(&[]);
    host.store(POINTER, &(u64::MAX - 18).to_le_bytes());
    let mut memory = [0; 64];
    let outcome = reporter.take(&mut host, &mut memory);
    assert_eq!(outcome, Err(Error::ValueOutOfRange));
}

#[test]
fn the_previous_boot_may_have_failed_repeatedly() {
    let (first, second) = ([section(b"one")], [section(b"another one")]);
    let expected = [status(&first), status(&second)];
    let reports: Vec<u8> = expected.iter().flat_map(encode).collect();
    let length = u32::try_from(reports.len()).unwrap();
    for spare in [0, 19, 100] {
        let mut host = host(&reports);
        let mut errors = BootErrors::new(&BootErrorRecord {
            length: length + spare,
            address: REPORT,
        });
        for expected in expected {
            let mut memory = [0; 0x100];
            let taken = errors.take(&mut host, &mut memory);
            assert_eq!(taken, Ok(Some(expected)));
        }
        for _ in 0..2 {
            assert_eq!(errors.take(&mut host, &mut []), Ok(None));
        }
        assert_eq!(writes(&host).len(), 2);
    }
}

#[test]
fn boot_errors_never_leave_their_region() {
    let mut memory = [0; 0x100];
    for length in 11..100 {
        let mut reports = encode(&status(&[]));
        let first = u32::try_from(reports.len()).unwrap();
        reports.extend(encode(&ErrorStatus {
            raw_data: &[0xDD; 100][..length],
            ..status(&[])
        }));
        let mut host = host(&reports);
        let mut errors = BootErrors::new(&BootErrorRecord {
            length: first + 30,
            address: REPORT,
        });
        assert!(matches!(errors.take(&mut host, &mut memory), Ok(Some(_))));
        let outcome = errors.take(&mut host, &mut memory);
        assert_eq!(outcome, Err(Error::UnexpectedEnd { position: 0 }));
        assert_eq!(errors.take(&mut host, &mut memory), Ok(None));
    }
    let mut host = host(&[]);
    let mut nothing = BootErrors::new(&BootErrorRecord::default());
    assert_eq!(nothing.take(&mut host, &mut memory), Ok(None));
}

#[test]
fn gremlins_cannot_hold_a_reporter() {
    let acknowledged = ErrorSource::AcknowledgedGeneric(acknowledged_source());
    let reporter = ErrorReporter::new(&acknowledged).unwrap();
    let mut boot = BootErrors::new(&BootErrorRecord {
        address: REPORT,
        length: 0x200,
    });
    Gremlin::torment(|gremlin| {
        let mut memory = [0; 0x200];
        reporter.take(gremlin, &mut memory).ok();
        boot.take(gremlin, &mut memory).ok();
    });
}
