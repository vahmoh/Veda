// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the core system resource table: groups, shared information and resources.

use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::processor::resource::{
    CoreResource, CoreResourceKind, CoreResources, ResourceGroup, TransferControllerInformation,
};

use crate::{assert_encoding, assert_table, codes, encode, seal, wire};

const SHARED: TransferControllerInformation = TransferControllerInformation {
    major_version: 1,
    minor_version: 0,
    address_low: 0xDF00_0000,
    address_high: 0,
    interrupt: 42,
    polarity: 2,
    trigger: 0,
    channel_count: 8,
    address_width: 32,
    first_request_line: 0,
    handshake_signals: 16,
    maximum_block_size: 4095,
};

fn encoded_information() -> Vec<u8> {
    wire![
        1_u16,
        0_u16,
        0xDF00_0000_u32,
        0_u32,
        42_u32,
        [2_u8, 0, 8, 32],
        0_u16,
        16_u16,
        4095_u32,
    ]
}

#[test]
fn groups_share_information() {
    assert_encoding(&SHARED, &encoded_information());
    let shared = encode(&SHARED);
    let resources = [
        CoreResource {
            kind: CoreResourceKind::Transfer,
            subkind: 1,
            identifier: 0,
            data: &[],
        },
        CoreResource {
            kind: CoreResourceKind::Transfer,
            subkind: 0,
            identifier: 1,
            data: b"channel",
        },
    ];
    let groups = [
        ResourceGroup {
            vendor: 0x5449_4E49,
            subsystem_vendor: 0,
            device: 0x9C60,
            subsystem_device: 0,
            revision: 2,
            shared: &shared,
            resources: List::new(&resources),
        },
        ResourceGroup::default(),
    ];
    let content = wire![
        83_u32,
        0x5449_4E49_u32,
        0_u32,
        0x9C60_u16,
        0_u16,
        2_u16,
        0_u16,
        28_u32,
        encoded_information(),
        12_u32,
        3_u16,
        1_u16,
        0_u32,
        19_u32,
        3_u16,
        0_u16,
        1_u32,
        b"channel",
        24_u32,
        [0_u8; 20],
    ];
    let expected = CoreResources {
        groups: List::new(&groups),
    };
    assert_table(&expected, &seal(*b"CSRT", 0, &content));
}

#[test]
fn shared_information_stays_inside_its_group() {
    let content = wire![24_u32, [0_u8; 16], 1_u32, [0_u8; 8]];
    let outcome = Reader::new(&content).read::<ResourceGroup<'_>>();
    assert!(outcome.is_err());
}

#[test]
fn every_name_has_its_code() {
    codes! {
        CoreResourceKind: u16 {
            Interrupt = 1,
            Timer = 2,
            Transfer = 3,
        }
    }
}
