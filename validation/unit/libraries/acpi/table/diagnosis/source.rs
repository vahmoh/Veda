// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the hardware error source table, one source of every kind included.

use acpi::foundation::address::{AddressSpace, GenericAddress};
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::diagnosis::source::{
    AcknowledgedGenericSource, BankFormat, ErrorSource, ErrorSources, ExpressBridge,
    ExpressEndpoint, ExpressRootPort, GenericSource, MachineCheck, MachineCheckBank,
    MachineCheckException, NonMaskableInterrupt, Notification, NotificationKind, SourceFlags,
    WritableSettings,
};

use crate::{
    assert_encoding, assert_table, codes, encode, positions, refuse, register, seal, wire,
};

const BANKS: [MachineCheckBank; 2] = [
    MachineCheckBank {
        number: 1,
        keeps_status: true,
        format: BankFormat::Intel,
        control_register: 0x404,
        control_data: 0x1234,
        status_register: 0x405,
        address_register: 0x406,
        detail_register: 0x407,
    },
    MachineCheckBank {
        number: 2,
        keeps_status: false,
        format: BankFormat::Unknown(9),
        control_register: 0x408,
        control_data: 0,
        status_register: 0x409,
        address_register: 0x40A,
        detail_register: 0x40B,
    },
];

fn encoded_banks() -> Vec<u8> {
    wire![
        [1_u8, 1, 1, 0],
        0x404_u32,
        0x1234_u64,
        0x405_u32,
        0x406_u32,
        0x407_u32,
        [2_u8, 0, 9, 0],
        0x408_u32,
        0_u64,
        0x409_u32,
        0x40A_u32,
        0x40B_u32,
    ]
}

fn notification() -> Notification {
    Notification {
        kind: NotificationKind::GeneralPurposeSignal,
        writable: WritableSettings {
            kind: true,
            error_window: true,
            ..WritableSettings::default()
        },
        poll_interval: 1,
        vector: 2,
        polling_threshold: 3,
        polling_window: 4,
        error_threshold: 5,
        error_window: 6,
    }
}

fn encoded_notification() -> Vec<u8> {
    wire![
        [7_u8, 28],
        0b10_0001_u16,
        1_u32,
        2_u32,
        3_u32,
        4_u32,
        5_u32,
        6_u32
    ]
}

fn endpoint() -> ExpressEndpoint {
    ExpressEndpoint {
        identifier: 4,
        flags: SourceFlags {
            is_firmware_first: true,
            has_firmware_assistance: true,
            ..SourceFlags::default()
        },
        is_enabled: true,
        preallocated_records: 1,
        sections_per_record: 2,
        bus: 0x11,
        segment: 0x2233,
        device: 5,
        function: 6,
        device_control: 7,
        uncorrectable_mask: 8,
        uncorrectable_severity: 9,
        correctable_mask: 10,
        advanced_control: 11,
    }
}

fn encoded_endpoint(kind: u16) -> Vec<u8> {
    wire![
        kind,
        4_u16,
        0_u16,
        [0b101_u8, 1],
        1_u32,
        2_u32,
        0x0022_3311_u32,
        5_u16,
        6_u16,
        7_u16,
        0_u16,
        8_u32,
        9_u32,
        10_u32,
        11_u32,
    ]
}

fn generic() -> GenericSource {
    GenericSource {
        identifier: 7,
        related_source: 0xFFFF,
        is_enabled: true,
        preallocated_records: 1,
        sections_per_record: 2,
        raw_data_length: 3,
        status_address: GenericAddress {
            space: AddressSpace::SystemMemory,
            width: 64,
            address: 0x9000,
            ..GenericAddress::default()
        },
        notification: notification(),
        status_length: 0x1000,
    }
}

fn encoded_generic(kind: u16) -> Vec<u8> {
    wire![
        kind,
        7_u16,
        0xFFFF_u16,
        [0_u8, 1],
        1_u32,
        2_u32,
        3_u32,
        register(0, 64, 0, 0, 0x9000),
        encoded_notification(),
        0x1000_u32,
    ]
}

fn sources() -> [ErrorSource<'static>; 10] {
    let check = MachineCheck {
        identifier: 2,
        flags: SourceFlags {
            is_global: true,
            ..SourceFlags::default()
        },
        is_enabled: true,
        preallocated_records: 1,
        sections_per_record: 1,
        notification: notification(),
        banks: List::new(&BANKS),
    };
    [
        ErrorSource::MachineCheckException(MachineCheckException {
            identifier: 1,
            flags: SourceFlags::default(),
            is_enabled: true,
            preallocated_records: 2,
            sections_per_record: 3,
            global_capability: 4,
            global_control: 5,
            banks: List::new(&BANKS),
        }),
        ErrorSource::CorrectedMachineCheck(check),
        ErrorSource::NonMaskableInterrupt(NonMaskableInterrupt {
            identifier: 3,
            preallocated_records: 1,
            sections_per_record: 2,
            raw_data_length: 3,
        }),
        ErrorSource::ExpressRootPort(ExpressRootPort {
            port: endpoint(),
            root_command: 12,
        }),
        ErrorSource::ExpressEndpoint(endpoint()),
        ErrorSource::ExpressBridge(ExpressBridge {
            bridge: endpoint(),
            secondary_uncorrectable_mask: 13,
            secondary_uncorrectable_severity: 14,
            secondary_advanced_control: 15,
        }),
        ErrorSource::Generic(generic()),
        ErrorSource::AcknowledgedGeneric(AcknowledgedGenericSource {
            source: generic(),
            acknowledgement: GenericAddress::default(),
            preserved_bits: !1,
            written_bits: 1,
        }),
        ErrorSource::DeferredMachineCheck(MachineCheck {
            banks: List::new(&[]),
            ..check
        }),
        ErrorSource::Unknown {
            kind: 13,
            data: &[13, 0, 7, 0, 1, 2, 3],
        },
    ]
}

fn encoded_sources() -> Vec<u8> {
    let check = |kind: u16| {
        wire![
            kind,
            2_u16,
            0_u16,
            [0b10_u8, 1],
            1_u32,
            1_u32,
            encoded_notification(),
        ]
    };
    wire![
        0_u16,
        1_u16,
        0_u16,
        [0_u8, 1],
        2_u32,
        3_u32,
        4_u64,
        5_u64,
        [2_u8, 0, 0, 0, 0, 0, 0, 0],
        encoded_banks(),
        check(1),
        [2_u8, 0, 0, 0],
        encoded_banks(),
        2_u16,
        3_u16,
        0_u32,
        1_u32,
        2_u32,
        3_u32,
        encoded_endpoint(6),
        12_u32,
        encoded_endpoint(7),
        encoded_endpoint(8),
        13_u32,
        14_u32,
        15_u32,
        encoded_generic(9),
        encoded_generic(10),
        register(0, 0, 0, 0, 0),
        !1_u64,
        1_u64,
        check(11),
        [0_u8; 4],
        [13_u8, 0, 7, 0, 1, 2, 3],
    ]
}

#[test]
fn every_kind_of_source_survives_the_trip() {
    let sources = sources();
    let bytes = seal(*b"HEST", 2, &wire![10_u32, encoded_sources()]);
    let expected = ErrorSources {
        sources: List::new(&sources),
    };
    assert_table(&expected, &bytes);
}

#[test]
fn sources_have_the_lengths_of_the_specification() {
    let lengths = sources().map(|source| encode(&source).len());
    assert_eq!(lengths, [96, 104, 20, 48, 44, 56, 64, 92, 48, 7]);
}

#[test]
fn kinds_without_a_length_end_the_list() {
    for kind in [3_u16, 4, 5] {
        let bytes = wire![kind, [0_u8; 100]];
        let mut sources = List::<ErrorSource<'_>>::from_reader(&Reader::new(&bytes)).iter();
        let outcome = sources.next().unwrap();
        assert_eq!(outcome, Err(Error::InvalidStructure { position: 0 }));
        assert_eq!(sources.next(), None);
    }
    let source = ErrorSource::Unknown {
        kind: 0x1_0000,
        data: &[0; 4],
    };
    assert_eq!(refuse(&source), Error::ValueOutOfRange);
    let bytes = wire![12_u16, 3_u16, 0_u32];
    assert!(Reader::new(&bytes).read::<ErrorSource<'_>>().is_err());
    let shortest = wire![12_u16, 4_u16];
    let source = ErrorSource::Unknown {
        kind: 12,
        data: &shortest,
    };
    assert_encoding(&source, &shortest);
    let source = ErrorSource::Unknown {
        kind: 12,
        data: &[0; 6],
    };
    assert_eq!(encode(&source), [12, 0, 6, 0, 0, 0]);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        BankFormat: u8 {
            Legacy = 0,
            Intel = 1,
            AdvancedMicroDevices = 2,
        }
        NotificationKind: u8 {
            Polled = 0,
            ExternalInterrupt = 1,
            LocalInterrupt = 2,
            SystemControlInterrupt = 3,
            NonMaskableInterrupt = 4,
            CorrectedMachineCheckInterrupt = 5,
            MachineCheckException = 6,
            GeneralPurposeSignal = 7,
            SynchronousExternalAbort = 8,
            SystemErrorInterrupt = 9,
            GlobalSystemInterrupt = 10,
            SoftwareDelegatedException = 11,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        WritableSettings {
            kind = 0,
            poll_interval = 1,
            polling_threshold = 2,
            polling_window = 3,
            error_threshold = 4,
            error_window = 5,
        }
    }
}
