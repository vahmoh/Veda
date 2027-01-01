// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the trusted platform module table: every start method, and short old tables.

use acpi::foundation::error::Error;
use acpi::table::security::module::{
    FirmwareFrameworkStart, ModuleLog, PlatformClass, PlatformModule, SecureMonitorInterruptFlags,
    SecureMonitorOperationFlags, SecureMonitorStart, SecurityProcessorStart, StartMethod,
};
use acpi::table::system::header::{Identity, Table};

use crate::{assert_table, encode, refuse, seal, wire};

const LOG: ModuleLog = ModuleLog {
    minimum_length: 0x1_0000,
    address: 0x7FFF_0000,
};

fn head(method: u32) -> Vec<u8> {
    wire![1_u16, 0_u16, 0xFED4_0000_u64, method]
}

#[test]
fn every_start_method_has_its_parameters() {
    let monitor = StartMethod::SecureMonitor(SecureMonitorStart {
        interrupt: 5,
        interrupt_flags: SecureMonitorInterruptFlags { is_supported: true },
        operation_flags: SecureMonitorOperationFlags { can_idle: true },
        function: 0xC200_0001,
    });
    let framework = StartMethod::FirmwareFramework(FirmwareFrameworkStart {
        flags: 1,
        attributes: 2,
        partition: 3,
    });
    let unknown = StartMethod::Unknown {
        kind: 14,
        data: b"twelve bytes",
    };
    let cases = [
        (StartMethod::NotAllowed(()), 0, vec![0; 12]),
        (StartMethod::Method(()), 2, vec![0; 12]),
        (StartMethod::MemoryMapped(()), 6, vec![0; 12]),
        (StartMethod::CommandBuffer(()), 7, vec![0; 12]),
        (StartMethod::CommandBufferWithMethod(()), 8, vec![0; 12]),
        (monitor, 11, wire![5_u32, [1_u8, 1, 0, 0], 0xC200_0001_u32]),
        (StartMethod::InterIntegratedCircuit(()), 12, vec![0; 12]),
        (framework, 15, wire![[1_u8, 2, 3, 0], [0_u8; 8]]),
        (unknown, 14, b"twelve bytes".to_vec()),
    ];
    for (start, method, parameters) in cases {
        for (log, trailer) in [
            (None, Vec::new()),
            (Some(LOG), wire![0x1_0000_u32, 0x7FFF_0000_u64]),
        ] {
            let expected = PlatformModule {
                class: PlatformClass::Server,
                control_address: 0xFED4_0000,
                start,
                log,
            };
            let content = wire![head(method), parameters.clone(), trailer];
            assert_table(&expected, &seal(*b"TPM2", 4, &content));
        }
    }
}

#[test]
fn a_security_processor_needs_more_room() {
    let expected = PlatformModule {
        class: PlatformClass::Server,
        control_address: 0xFED4_0000,
        start: StartMethod::SecurityProcessor(SecurityProcessorStart {
            start_address: 1,
            reply_address: 2,
        }),
        log: None,
    };
    let content = wire![head(13), 1_u64, 2_u64];
    assert_table(&expected, &seal(*b"TPM2", 4, &content));
    for rest in [8, 12, 16] {
        let longer = seal(*b"TPM2", 4, &wire![content.clone(), vec![3_u8; rest]]);
        let table = Table::<PlatformModule<'_>>::parse(&longer).unwrap();
        assert_eq!(table.content, expected);
    }
    let logged = PlatformModule {
        log: Some(LOG),
        ..expected
    };
    assert_eq!(refuse(&logged), Error::ValueOutOfRange);
}

#[test]
fn unknown_parameters_may_need_more_room() {
    let bytes: Vec<u8> = (1..=24).collect();
    for length in 0..=24 {
        let module = |log| PlatformModule {
            start: StartMethod::Unknown {
                kind: 14,
                data: &bytes[..length],
            },
            log,
            ..PlatformModule::default()
        };
        if length == 24 {
            assert_eq!(refuse(&module(None)), Error::ValueOutOfRange);
            continue;
        }
        let mut data = bytes[..length].to_vec();
        data.resize(length.max(12), 0);
        let table = encode(&Table::new(Identity::default(), module(None)));
        assert_eq!(table[52..], data);
        let table = Table::<PlatformModule<'_>>::parse(&table).unwrap();
        let expected = StartMethod::Unknown {
            kind: 14,
            data: &data,
        };
        assert_eq!((table.content.start, table.content.log), (expected, None));
        if length > 12 {
            assert_eq!(refuse(&module(Some(LOG))), Error::ValueOutOfRange);
        }
    }
}

#[test]
fn tables_without_a_whole_log_have_none() {
    for extra in [0, 4, 12, 13, 23] {
        let bytes = seal(*b"TPM2", 3, &wire![head(2), vec![7_u8; extra]]);
        let table = Table::<PlatformModule<'_>>::parse(&bytes).unwrap();
        assert_eq!(table.content.start, StartMethod::Method(()));
        assert_eq!(table.content.log, None);
        assert_eq!(encode(&table).len(), 64);
    }
}
