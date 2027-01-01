// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the tables whose entries are named by universally unique identifiers.

use acpi::foundation::address::GenericAddress;
use acpi::foundation::identifier::UniversallyUniqueIdentifier;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::firmware::service::{
    FirmwareService, ManagementCommunication, MiscellaneousEntries, MiscellaneousEntry,
    SYSTEM_MANAGEMENT_COMMUNICATION,
};

use crate::{assert_encoding, assert_table, encode, register, seal, wire};

#[test]
fn services_keep_their_data_behind_an_offset() {
    let communication = ManagementCommunication {
        interrupt: 0xB2,
        buffer_address: 0x7000_0000,
        invocation: None,
    };
    let data = encode(&communication);
    assert_eq!(data, wire![0xB2_u32, 0x7000_0000_u64]);
    let expected = FirmwareService {
        identifier: SYSTEM_MANAGEMENT_COMMUNICATION,
        data: &data,
    };
    let content = wire![
        [0xE2_u8, 0xD8, 0x8E, 0xC6, 0xC6, 0x9D, 0xBD, 0x4C],
        [0x9D_u8, 0x94, 0xDB, 0x65, 0xAC, 0xC5, 0xC3, 0x32],
        54_u16,
        data.clone(),
    ];
    assert_table(&expected, &seal(*b"UEFI", 1, &content));
    assert_eq!(Reader::new(&data).read(), Ok(communication));
    let newer = ManagementCommunication {
        invocation: Some(GenericAddress {
            address: 1,
            ..GenericAddress::ABSENT
        }),
        ..communication
    };
    assert_encoding(&newer, &wire![data, register(0, 0, 0, 0, 1)]);
}

#[test]
fn miscellaneous_entries_follow_each_other() {
    let identifier = UniversallyUniqueIdentifier::new(5);
    let entries = [
        MiscellaneousEntry {
            identifier,
            revision: 1,
            producer: 2,
            data: b"data",
        },
        MiscellaneousEntry::default(),
    ];
    let expected = MiscellaneousEntries {
        entries: List::new(&entries),
    };
    let content = wire![
        identifier.bytes(),
        32_u32,
        1_u32,
        2_u32,
        b"data",
        [0_u8; 16],
        28_u32,
        0_u64,
    ];
    assert_table(&expected, &seal(*b"MISC", 1, &content));
}
