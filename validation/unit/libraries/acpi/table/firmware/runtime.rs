// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the platform runtime mechanism table and its nested offsets.

use acpi::foundation::error::Error;
use acpi::foundation::identifier::UniversallyUniqueIdentifier;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::firmware::runtime::{
    RuntimeCommand, RuntimeContext, RuntimeHandler, RuntimeMechanism, RuntimeMemoryRange,
    RuntimeMemoryRanges, RuntimeModule, RuntimeRequest, RuntimeStatus,
};
use acpi::table::system::header::Table;

use crate::{assert_encoding, assert_table, codes, encode, seal, wire};

const PLATFORM: UniversallyUniqueIdentifier = UniversallyUniqueIdentifier::new(1);
const MODULE: UniversallyUniqueIdentifier = UniversallyUniqueIdentifier::new(2);
const HANDLER: UniversallyUniqueIdentifier = UniversallyUniqueIdentifier::new(3);

fn content() -> Vec<u8> {
    let handler = |number: u64| {
        wire![
            0_u16,
            44_u16,
            HANDLER.bytes(),
            number,
            number + 1,
            number + 2,
        ]
    };
    wire![
        PLATFORM.bytes(),
        60_u32,
        2_u32,
        0_u16,
        126_u16,
        MODULE.bytes(),
        1_u16,
        2_u16,
        2_u16,
        38_u32,
        0x9000_u64,
        handler(1),
        handler(4),
        0_u16,
        38_u16,
        MODULE.bytes(),
        0_u16,
        0_u16,
        0_u16,
        0_u32,
        0_u64,
    ]
}

#[test]
fn modules_contain_their_handlers() {
    let handlers = [1, 4].map(|number| RuntimeHandler {
        revision: 0,
        identifier: HANDLER,
        address: number,
        static_data_address: number + 1,
        parameter_address: number + 2,
    });
    let modules = [
        RuntimeModule {
            revision: 0,
            identifier: MODULE,
            major_version: 1,
            minor_version: 2,
            memory_ranges_address: 0x9000,
            handlers: List::new(&handlers),
        },
        RuntimeModule {
            identifier: MODULE,
            ..RuntimeModule::default()
        },
    ];
    let expected = RuntimeMechanism {
        platform: PLATFORM,
        modules: List::new(&modules),
    };
    assert_table(&expected, &seal(*b"PRMT", 0, &content()));
}

#[test]
fn a_module_cannot_promise_more_handlers_than_it_holds() {
    let mut content = content();
    content[48] = 3;
    let bytes = seal(*b"PRMT", 0, &content);
    let table = Table::<RuntimeMechanism<'_>>::parse(&bytes).unwrap();
    let mut modules = table.content.modules.iter();
    assert_eq!(
        modules.next(),
        Some(Err(Error::UnexpectedEnd { position: 186 }))
    );
    assert!(modules.next().unwrap().is_ok());
}

#[test]
fn handlers_are_found_by_their_identifier() {
    let mut content = content();
    let second = 24 + 38 + 44 + 4;
    content[second..second + 16].copy_from_slice(&PLATFORM.bytes());
    let bytes = seal(*b"PRMT", 0, &content);
    let table = Table::<RuntimeMechanism<'_>>::parse(&bytes).unwrap();
    for (identifier, address) in [(HANDLER, 1), (PLATFORM, 4)] {
        let (module, handler) = table.content.find(identifier).unwrap();
        assert_eq!((module.major_version, module.minor_version), (1, 2));
        assert_eq!((handler.identifier, handler.address), (identifier, address));
    }
    assert_eq!(table.content.find(MODULE), None);
}

#[test]
fn requests_travel_through_the_runtime_region() {
    let request = RuntimeRequest {
        status: RuntimeStatus::HandlerNotFound,
        firmware_status: 0x8000_0000_0000_0007,
        command: RuntimeCommand::StartTransaction,
        handler: HANDLER,
    };
    let bytes = wire![3_u8, 0x8000_0000_0000_0007_u64, 1_u8, HANDLER.bytes()];
    assert_eq!(bytes.len(), 26);
    assert_encoding(&request, &bytes);
}

#[test]
fn handlers_are_called_with_a_context() {
    let context = RuntimeContext {
        revision: 1,
        handler: HANDLER,
        static_data_address: 0x8000,
        memory_ranges_address: 0x9000,
    };
    let mut bytes = wire![
        b"PRMC",
        1_u16,
        0_u16,
        HANDLER.bytes(),
        0x8000_u64,
        0x9000_u64,
    ];
    assert_encoding(&context, &bytes);
    bytes[0] = b'Q';
    let outcome = Reader::new(&bytes).read::<RuntimeContext>();
    assert_eq!(outcome, Err(Error::SignatureMismatch));
    let ranges = [1, 2].map(|number| RuntimeMemoryRange {
        physical_address: number,
        virtual_address: number << 32,
        length: 0x1000,
    });
    let ranges = RuntimeMemoryRanges {
        ranges: List::new(&ranges),
    };
    let expected = wire![
        2_u64,
        1_u64,
        1_u64 << 32,
        0x1000_u32,
        2_u64,
        2_u64 << 32,
        0x1000_u32,
    ];
    assert_eq!(encode(&ranges), expected);
    assert_encoding(&ranges, &expected);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        RuntimeCommand: u8 {
            RunService = 0,
            StartTransaction = 1,
            EndTransaction = 2,
        }
        RuntimeStatus: u8 {
            Success = 0,
            HandlerError = 1,
            InvalidCommand = 2,
            HandlerNotFound = 3,
            TransactionRunning = 4,
            TransactionMissing = 5,
        }
    }
}
