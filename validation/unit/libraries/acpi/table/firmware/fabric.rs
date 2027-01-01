// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the fabric boot table: its lists, its heap and everything that is kept there.

use std::net::{Ipv4Addr, Ipv6Addr};

use acpi::foundation::address::PeripheralAddress;
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::foundation::text::Text;
use acpi::table::firmware::fabric::{
    FabricAvailability, FabricBoot, FabricDiscovery, FabricFlags, FabricHost, FabricHostFlags,
    FabricIdentifierKind, FabricInterface, FabricInterfaceDetails, FabricInterfaceFlags,
    FabricNamespace, FabricNamespaceExtension, FabricNamespaceExtensionFlags, FabricNamespaceFlags,
    FabricPolicy, FabricPriority, FabricProfile, FabricProfileFlags, FabricRequirement,
    FabricSecretFlags, FabricTransport, FabricTransportFlags,
};
use acpi::table::firmware::internet::AddressOrigin;
use acpi::table::system::header::{Identity, Table};

use crate::{assert_table, codes, encode, positions, refuse, seal, wire};

const ADDRESS: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 10, 0, 0, 1];
const SERVER: Ipv6Addr = Ipv4Addr::new(10, 0, 0, 1).to_ipv6_mapped();
const FLAGS: FabricFlags = FabricFlags { is_valid: true };

const HOST: FabricHost<'static> = FabricHost {
    flags: FabricHostFlags {
        is_valid: true,
        has_configured_identifier: true,
        has_configured_name: true,
        priority: FabricPriority::Selected,
    },
    identifier: *b"host identifier.",
    name: Text::new(b"nqn.host"),
};

const INTERFACE: FabricInterface<'static> = FabricInterface {
    index: 1,
    flags: FLAGS,
    transport: FabricTransport::TransmissionControl,
    details: Some(FabricInterfaceDetails {
        transport: FabricTransport::TransmissionControl,
        interface: 1,
        flags: FabricInterfaceFlags {
            is_valid: true,
            is_global_route: true,
            is_dynamically_configured: true,
        },
        function: PeripheralAddress {
            function: 1,
            device: 2,
            bus: 3,
        },
        segment: 4,
        hardware_address: [1, 2, 3, 4, 5, 6],
        virtual_network: 7,
        origin: AddressOrigin::Manual,
        address: SERVER,
        prefix_length: 120,
        gateway: SERVER,
        route_metric: 500,
        primary_name_service: SERVER,
        secondary_name_service: SERVER,
        configuration_service: SERVER,
        host_name: Text::new(b"host"),
    }),
};

const NAMESPACE: FabricNamespace<'static> = FabricNamespace {
    index: 1,
    flags: FabricNamespaceFlags {
        is_valid: true,
        is_not_bootable: true,
        has_profile: true,
        has_dynamic_root_path: true,
        has_extension: true,
        has_separate_discovery: true,
        is_discovered: true,
        availability: FabricAvailability::Unavailable,
    },
    transport: FabricTransport::TransmissionControl,
    transport_flags: FabricTransportFlags {
        is_valid: true,
        requires_header_digest: true,
        requires_data_digest: true,
    },
    discovery: 2,
    address: &ADDRESS,
    service: Text::new(b"4420"),
    port: 3,
    namespace: 4,
    identifier_kind: FabricIdentifierKind::UniversallyUnique,
    identifier: *b"sixteen letters.",
    profile: 5,
    primary_interface: 6,
    secondary_interfaces: &[2, 3],
    name: Text::new(b"nqn.subsystem"),
    extension: Some(FabricNamespaceExtension {
        namespace: 1,
        flags: FabricNamespaceExtensionFlags {
            is_valid: true,
            has_configured_queue_size: true,
        },
        controller: 2,
        queue_size: 32,
        root_path: Text::new(b"path"),
    }),
};

const PROFILE: FabricProfile<'static> = FabricProfile {
    index: 1,
    flags: FabricProfileFlags {
        is_valid: true,
        authentication: FabricRequirement::Required,
        authentication_policy: FabricPolicy::Driver,
        secure_channel: FabricRequirement::Optional,
        secure_channel_policy: FabricPolicy::Administrator,
        restricts_ciphers: true,
        restricts_groups: true,
        restricts_hash_functions: true,
    },
    secret_flags: FabricSecretFlags {
        is_management_interface_address: true,
    },
    channel_algorithms: &[1],
    authentication_protocols: &[2],
    ciphers: &[3],
    groups: &[4],
    hash_functions: &[5],
    secret_path: Text::new(b"key"),
};

const DISCOVERY: FabricDiscovery<'static> = FabricDiscovery {
    flags: FLAGS,
    index: 1,
    interface: 2,
    profile: 3,
    address: Text::new(b"tcp://10.0.0.1"),
    name: Text::new(b"nqn.discovery"),
};

fn structures() -> Vec<u8> {
    wire![
        [2_u8, 0x17],
        b"host identifier.",
        416_u32,
        8_u16,
        [0_u8; 8],
        [3_u8, 1, 1, 3],
        [0_u8; 12],
        432_u32,
        128_u16,
        [0_u8; 10],
        [4_u8, 1, 0, 0x7F, 1, 3, 7, 0, 2, 0],
        576_u32,
        16_u16,
        608_u32,
        4_u16,
        3_u16,
        4_u32,
        3_u8,
        b"sixteen letters.",
        [5_u8, 6, 0],
        624_u32,
        2_u16,
        640_u32,
        13_u16,
        656_u32,
        18_u16,
        [0_u8; 62],
        [5_u8, 1, 0x2D, 0x0F, 2, 0],
        704_u32,
        1_u16,
        720_u32,
        1_u16,
        736_u32,
        1_u16,
        752_u32,
        1_u16,
        768_u32,
        1_u16,
        784_u32,
        3_u16,
        [0_u8; 22],
        [6_u8, 1, 1, 2, 3, 0],
        800_u32,
        14_u16,
        816_u32,
        13_u16,
        [0_u8; 14],
    ]
}

fn heap() -> Vec<u8> {
    wire![
        b"nqn.host",
        [0_u8; 8],
        [7_u8, 1, 3, 1, 1, 0, 7],
        [0x0311_u16, 4],
        [1_u8, 2, 3, 4, 5, 6],
        7_u16,
        1_u8,
        ADDRESS,
        120_u8,
        ADDRESS,
        0_u8,
        500_u16,
        [ADDRESS; 3],
        560_u32,
        4_u16,
        [0_u8; 18],
        b"host",
        [0_u8; 12],
        ADDRESS,
        [0_u8; 16],
        b"4420",
        [0_u8; 12],
        [2_u8, 3],
        [0_u8; 14],
        b"nqn.subsystem",
        [0_u8; 3],
        [9_u8, 1, 1, 0, 3, 0, 0, 0],
        [2_u16, 32],
        688_u32,
        4_u16,
        [0_u8; 14],
        b"path",
        [0_u8; 12],
        1_u8,
        [0_u8; 15],
        2_u8,
        [0_u8; 15],
        3_u8,
        [0_u8; 15],
        4_u8,
        [0_u8; 15],
        5_u8,
        [0_u8; 15],
        b"key",
        [0_u8; 13],
        b"tcp://10.0.0.1",
        [0_u8; 2],
        b"nqn.discovery",
        [0_u8; 3],
        b"driver",
        0_u8,
    ]
}

#[test]
fn structures_come_first_and_the_heap_last() {
    let content = wire![
        [416_u32, 423],
        832_u32,
        6_u16,
        1_u8,
        [0_u8; 13],
        [1_u8, 1, 0, 0, 64, 0, 1, 0],
        128_u32,
        [32_u16, 1],
        160_u32,
        [32_u8, 0, 1, 1],
        192_u32,
        [128_u8, 0, 1, 1],
        320_u32,
        [64_u8, 0, 1, 1],
        384_u32,
        [32_u8, 0, 1, 1],
        [0_u8; 16],
        structures(),
        heap(),
    ];
    let expected = FabricBoot {
        minor_revision: 1,
        host: Some(HOST),
        interfaces: List::new(&[INTERFACE]),
        namespaces: List::new(&[NAMESPACE]),
        profiles: List::new(&[PROFILE]),
        discoveries: List::new(&[DISCOVERY]),
        driver_signature: b"driver",
    };
    let bytes = seal(*b"NBFT", 1, &content);
    assert_table(&expected, &bytes);
    let mut reader = Reader::new(&bytes);
    reader.skip(36).unwrap();
    assert_eq!(reader.read(), Ok(expected));
    assert!(reader.is_empty());
}

#[test]
fn lists_of_many_share_one_heap() {
    let interfaces = [INTERFACE; 3];
    let namespaces = [NAMESPACE, FabricNamespace::default(), NAMESPACE];
    let boot = FabricBoot {
        interfaces: List::new(&interfaces),
        namespaces: List::new(&namespaces),
        ..FabricBoot::default()
    };
    let bytes = encode(&Table::new(Identity::default(), boot));
    let table = Table::<FabricBoot<'_>>::parse(&bytes).unwrap();
    assert_eq!(table.content, boot);
    let heap: [u8; 4] = bytes[36..40].try_into().unwrap();
    assert_eq!(u32::from_le_bytes(heap), 128 + 3 * 32 + 3 * 128);
    let empty = encode(&Table::<FabricBoot<'_>>::default());
    assert_eq!(empty[36..44], wire![[128_u32, 0]]);
    assert_eq!(empty.len(), 128);
}

#[test]
fn a_heap_may_lie_anywhere() {
    let mut content = wire![
        [128_u32, 16],
        [0_u8; 20],
        [1_u8, 1, 0, 0, 64, 0, 1, 0],
        144_u32,
        [32_u16, 1],
        [0_u8; 48],
        b"nqn.early",
        [0_u8; 7],
        [2_u8, 1],
        [0_u8; 16],
        128_u32,
        9_u16,
        [0_u8; 8],
    ];
    let read = |content: &[u8]| {
        let bytes = seal(*b"NBFT", 1, content).leak();
        let table = Table::<FabricBoot<'_>>::parse(bytes)?;
        Ok(table.content.host.map(|host| host.name))
    };
    assert_eq!(read(&content), Ok(Some(Text::from("nqn.early"))));
    content[126..130].copy_from_slice(&171_u32.to_le_bytes());
    assert_eq!(read(&content), Err(Error::UnexpectedEnd { position: 171 }));
}

#[test]
fn an_internet_address_has_sixteen_bytes() {
    assert_eq!(NAMESPACE.internet_address(), Some(SERVER));
    assert_eq!(FabricNamespace::default().internet_address(), None);
}

#[test]
fn texts_may_not_contain_their_terminator() {
    let host = FabricHost {
        name: Text::from("nqn\0host"),
        ..FabricHost::default()
    };
    let boot = FabricBoot {
        host: Some(host),
        ..FabricBoot::default()
    };
    let table = Table::new(Identity::default(), boot);
    assert_eq!(refuse(&table), Error::ValueOutOfRange);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        FabricPriority: u8 {
            Unspecified = 0,
            Unselected = 1,
            Selected = 2,
        }
        FabricAvailability: u8 {
            Unspecified = 0,
            Available = 1,
            Unavailable = 2,
        }
        FabricIdentifierKind: u8 {
            None = 0,
            ExtendedUnique = 1,
            GloballyUnique = 2,
            UniversallyUnique = 3,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        FabricHostFlags {
            is_valid = 0,
            has_configured_identifier = 1,
            has_configured_name = 2,
            priority = 3..=4,
        }
        FabricNamespaceFlags {
            is_valid = 0,
            is_not_bootable = 1,
            has_profile = 2,
            has_dynamic_root_path = 3,
            has_extension = 4,
            has_separate_discovery = 5,
            is_discovered = 6,
            availability = 7..=8,
        }
        FabricProfileFlags {
            is_valid = 0,
            authentication = 1..=2,
            authentication_policy = 3..=4,
            secure_channel = 5..=6,
            secure_channel_policy = 7..=8,
            restricts_ciphers = 9,
            restricts_groups = 10,
            restricts_hash_functions = 11,
        }
    }
}
