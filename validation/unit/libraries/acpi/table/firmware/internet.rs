// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the internet boot table: structures, texts and the signatures it goes by.

use std::net::{Ipv4Addr, Ipv6Addr};

use acpi::foundation::address::PeripheralAddress;
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::text::Text;
use acpi::foundation::writer::Writer;
use acpi::table::firmware::internet::{
    AddressOrigin, InternetAuthentication, InternetBoot, InternetBootFlags, InternetConnection,
    InternetInitiator, InternetInitiatorFlags, InternetInterface, InternetInterfaceFlags,
    InternetTarget, InternetTargetFlags,
};
use acpi::table::system::header::{Identity, Table};

use crate::{assert_table, codes, encode, refuse, seal, wire};

const NOWHERE: [u8; 16] = [0; 16];

const fn mapped(last: u8) -> Ipv6Addr {
    Ipv4Addr::new(10, 0, 0, last).to_ipv6_mapped()
}

fn initiator() -> InternetInitiator<'static> {
    InternetInitiator {
        flags: InternetInitiatorFlags {
            is_valid: true,
            is_boot_source: true,
        },
        name_service: mapped(1),
        name: Text::from("iqn.initiator"),
        ..InternetInitiator::default()
    }
}

fn interface() -> InternetInterface<'static> {
    InternetInterface {
        flags: InternetInterfaceFlags {
            is_valid: true,
            is_boot_source: true,
            is_global: true,
        },
        address: mapped(2),
        prefix_length: 120,
        origin: AddressOrigin::DynamicConfiguration,
        gateway: mapped(3),
        primary_name_service: mapped(4),
        secondary_name_service: mapped(5),
        configuration_service: mapped(6),
        virtual_network: 7,
        hardware_address: [1, 2, 3, 4, 5, 6],
        function: PeripheralAddress {
            function: 1,
            device: 2,
            bus: 3,
        },
        host_name: Text::from("host"),
        ..InternetInterface::default()
    }
}

fn target() -> InternetTarget<'static> {
    InternetTarget {
        index: 1,
        flags: InternetTargetFlags {
            is_valid: true,
            is_boot_source: true,
            uses_authentication_service: true,
            uses_reverse_authentication_service: true,
        },
        address: mapped(7),
        port: 3260,
        logical_unit: [0, 1, 0, 0, 0, 0, 0, 0],
        authentication: InternetAuthentication::Mutual,
        interface: 0,
        name: Text::from("iqn.target"),
        user: Text::from("user"),
        secret: b"se\0cret",
        reverse_user: Text::from("resu"),
        reverse_secret: b"terces",
    }
}

#[test]
fn every_structure_finds_its_place() {
    let connections = [
        InternetConnection {
            interface: Some(interface()),
            target: Some(target()),
        },
        InternetConnection::default(),
    ];
    let expected = InternetBoot {
        flags: InternetBootFlags {
            allows_single_login_only: true,
        },
        connections: List::new(&connections),
        initiator: Some(initiator()),
    };
    let content = wire![
        [0_u8; 12],
        [1_u8, 1, 18, 0, 0, 1],
        [0_u16, 352, 80, 208, 0, 0],
        [0_u8; 14],
        [3_u8, 1, 102, 0, 0, 7],
        mapped(2).octets(),
        [120_u8, 3],
        mapped(3).octets(),
        mapped(4).octets(),
        mapped(5).octets(),
        mapped(6).octets(),
        7_u16,
        [1_u8, 2, 3, 4, 5, 6],
        [0x0311_u16, 4, 192],
        [0_u8; 10],
        b"host",
        [0_u8; 12],
        [4_u8, 1, 54, 0, 1, 15],
        mapped(7).octets(),
        3260_u16,
        [0_u8, 1, 0, 0, 0, 0, 0, 0],
        [2_u8, 0],
        [10_u16, 272, 4, 288, 7, 304, 4, 320, 6, 336],
        [0_u8; 10],
        b"iqn.target",
        [0_u8; 6],
        b"user",
        [0_u8; 12],
        b"se\0cret",
        [0_u8; 9],
        b"resu",
        [0_u8; 12],
        b"terces",
        [0_u8; 10],
        [2_u8, 1, 74, 0, 0, 3],
        mapped(1).octets(),
        [NOWHERE; 3],
        [13_u16, 432],
        [0_u8; 6],
        b"iqn.initiator",
        [0_u8; 2],
    ];
    assert_table(&expected, &seal(*b"iBFT", 1, &content));
}

#[test]
fn the_control_structure_has_room_for_two_connections_or_more() {
    let empty = wire![[0_u8; 12], [1_u8, 1, 18, 0, 0, 0], [0_u16; 6]];
    let table = seal(*b"iBFT", 1, &empty);
    let vacancies = [InternetConnection::default(); 2];
    let expected = InternetBoot {
        connections: List::new(&vacancies),
        ..InternetBoot::default()
    };
    assert_table(&expected, &table);
    assert_eq!(encode(&Table::<InternetBoot<'_>>::default())[36..], empty);
    let connections = [InternetConnection {
        target: Some(InternetTarget::default()),
        ..InternetConnection::default()
    }; 3];
    let boot = InternetBoot {
        connections: List::new(&connections),
        ..InternetBoot::default()
    };
    let bytes = encode(&Table::new(Identity::default(), boot));
    assert_eq!(bytes[48..58], [1, 1, 22, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(bytes[58..70], wire![[0_u16, 80, 0, 144, 0, 208]]);
    assert_eq!(bytes.len(), 208 + 54 + 1);
    let table = Table::<InternetBoot<'_>>::parse(&bytes).unwrap();
    assert_eq!(table.content, boot);
}

#[test]
fn a_nameless_initiator_ends_the_table() {
    let boot = InternetBoot {
        initiator: Some(InternetInitiator::default()),
        ..InternetBoot::default()
    };
    let bytes = encode(&Table::new(Identity::default(), boot));
    assert_eq!(bytes.len(), 80 + 74 + 1);
}

#[test]
fn three_signatures_introduce_the_same_table() {
    let content = wire![[0_u8; 12], [1_u8, 1, 18, 0, 0, 0], [0_u16; 6]];
    for signature in [*b"iBFT", *b"IBFT", *b"BIFT"] {
        let bytes = seal(signature, 1, &content);
        let table = Table::<InternetBoot<'_>>::parse(&bytes).unwrap();
        assert_eq!(encode(&table), seal(*b"iBFT", 1, &content));
    }
    let bytes = seal(*b"TFBI", 1, &content);
    let result = Table::<InternetBoot<'_>>::parse(&bytes);
    assert_eq!(result.err(), Some(Error::SignatureMismatch));
}

#[test]
fn references_that_lead_astray_are_refused() {
    let connect = |interface: u16, target: u16| {
        let content = wire![
            [0_u8; 12],
            [1_u8, 1, 18, 0, 0, 0],
            [0_u16, 0, interface, target, 0, 0],
            [4_u8, 1, 54, 0, 0, 0],
            [0_u8; 96],
        ];
        let bytes = seal(*b"iBFT", 1, &content);
        let table = Table::<InternetBoot<'_>>::parse(&bytes).unwrap();
        let connections = table.content.connections.iter();
        connections
            .map(|connection| connection.map(|connection| connection.target.is_some()))
            .collect::<Vec<_>>()
    };
    assert_eq!(connect(0, 66), [Ok(true), Ok(false)]);
    assert_eq!(connect(66, 0), [Err(Error::SignatureMismatch), Ok(false)]);
    for outside in [1, 35, 67, u16::MAX] {
        assert!(matches!(connect(0, outside)[..], [Err(_), Ok(false)]));
    }
}

#[test]
fn a_table_that_outgrows_its_offsets_is_refused() {
    let name = "x".repeat(0xFFFF);
    let connections = [InternetConnection {
        target: Some(InternetTarget {
            name: Text::from(name.as_str()),
            user: Text::from("beyond"),
            ..InternetTarget::default()
        }),
        ..InternetConnection::default()
    }];
    let boot = InternetBoot {
        connections: List::new(&connections),
        ..InternetBoot::default()
    };
    let table = Table::new(Identity::default(), boot);
    assert_eq!(refuse(&table), Error::ValueOutOfRange);
}

#[test]
fn the_content_needs_its_header() {
    let result = Writer::new(&mut [0; 256]).write(&InternetBoot::default());
    assert_eq!(result, Err(Error::Unsupported));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        AddressOrigin: u8 {
            Other = 0,
            Manual = 1,
            WellKnown = 2,
            DynamicConfiguration = 3,
            RouterAdvertisement = 4,
            Unchanged = 15,
        }
        InternetAuthentication: u8 {
            None = 0,
            OneWay = 1,
            Mutual = 2,
        }
    }
}
