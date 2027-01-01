// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the memory topology: parents come first, whichever way lengths are counted.

use acpi::foundation::error::Error;
use acpi::foundation::identifier::UniversallyUniqueIdentifier;
use acpi::foundation::list::List;
use acpi::table::memory::module::{
    MemoryDevice, MemoryDeviceFlags, MemoryModule, MemoryPersistence, MemoryTopology, MemoryUnit,
    NestedMemoryController, NestedMemoryDevice, NestedMemoryModule, NestedMemorySocket,
    NestedMemoryTopology, VendorMemoryDevice,
};
use acpi::table::system::header::Table;

use crate::{assert_table, codes, positions, refuse, seal, wire};

const FLAGS: MemoryDeviceFlags = MemoryDeviceFlags {
    is_top_level: true,
    is_physical: true,
    persistence: MemoryPersistence::Persistent,
};

fn devices() -> [MemoryDevice<'static>; 4] {
    [
        MemoryDevice::Socket(MemoryUnit {
            flags: FLAGS,
            children: 1,
            identifier: 1,
        }),
        MemoryDevice::Controller(MemoryUnit {
            flags: MemoryDeviceFlags::default(),
            children: 1,
            identifier: 2,
        }),
        MemoryDevice::Module(MemoryModule {
            flags: MemoryDeviceFlags::default(),
            children: 0,
            management_handle: 3,
        }),
        MemoryDevice::Vendor(VendorMemoryDevice {
            flags: MemoryDeviceFlags::default(),
            children: 0,
            identifier: UniversallyUniqueIdentifier::new(0x0011_2233_4455_6677_8899_AABB_CCDD_EEFF),
            data: b"own",
        }),
    ]
}

fn content(lengths: [u16; 3]) -> Vec<u8> {
    let [socket, controller, module] = lengths;
    wire![
        2_u32,
        [0_u8, 0],
        socket,
        0xB_u16,
        0_u16,
        1_u32,
        1_u16,
        0_u16,
        [1_u8, 0],
        controller,
        0_u32,
        1_u32,
        2_u16,
        0_u16,
        [2_u8, 0],
        module,
        0_u32,
        0_u32,
        3_u32,
        [0xFF_u8, 0],
        31_u16,
        0_u32,
        0_u32,
        [0x33_u8, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66],
        [0x88_u8, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        b"own",
    ]
}

#[test]
fn the_tree_is_listed_parent_first() {
    let devices = devices();
    let expected = MemoryTopology {
        children: 2,
        devices: List::new(&devices),
    };
    assert_table(&expected, &seal(*b"PMTT", 2, &content([16; 3])));
    let nested = seal(*b"PMTT", 2, &content([48, 32, 16]));
    let table = Table::<MemoryTopology<'_>>::parse(&nested).unwrap();
    assert_eq!(table.content, expected);
}

#[test]
fn damaged_devices_do_not_hide_the_next() {
    let bytes = seal(*b"PMTT", 2, &content([8, 16, 1]));
    let table = Table::<MemoryTopology<'_>>::parse(&bytes).unwrap();
    let mut devices = table.content.devices.iter();
    let error = Error::UnexpectedEnd { position: 48 };
    assert_eq!(devices.next(), Some(Err(error)));
    assert!(devices.next().is_some());
    assert!(devices.count() < 10);
}

#[test]
fn a_kind_must_fit_its_field() {
    let device = MemoryDevice::Unknown {
        kind: 0x100,
        data: &[0; 16],
    };
    assert_eq!(refuse(&device), Error::ValueOutOfRange);
}

#[test]
fn unknown_kinds_keep_everything_up_to_the_next() {
    let mut content = wire![
        1_u32,
        [3_u8, 0],
        24_u16,
        0_u32,
        0_u64,
        0x1122_3344_5566_7788_u64
    ];
    content.extend(wire![[2_u8, 0], 16_u16, 0_u32, 0_u32, 9_u32]);
    let bytes = seal(*b"PMTT", 2, &content);
    let table = Table::<MemoryTopology<'_>>::parse(&bytes).unwrap();
    let devices: Vec<_> = table.content.devices.iter().map(Result::unwrap).collect();
    assert_eq!(devices.len(), 2);
    let MemoryDevice::Unknown { kind: 3, data } = devices[0] else {
        panic!("{devices:?}");
    };
    assert!(data.ends_with(&0x1122_3344_5566_7788_u64.to_le_bytes()));
}

fn nested_topology() -> Vec<u8> {
    wire![
        0_u32,
        [0_u8, 0],
        104_u16,
        1_u16,
        0_u16,
        7_u16,
        0_u16,
        [1_u8, 0],
        60_u16,
        2_u16,
        0_u16,
        80_u32,
        90_u32,
        12_800_u32,
        6_400_u32,
        64_u16,
        8_u16,
        0_u16,
        2_u16,
        3_u32,
        4_u32,
        [2_u8, 0],
        20_u16,
        10_u16,
        0_u16,
        5_u16,
        0_u16,
        16_384_u32,
        0x1101_u32,
        [1_u8, 0],
        32_u16,
        0_u16,
        0_u16,
        [0_u8; 24],
        [2_u8, 0],
        20_u16,
        3_u16,
        0_u16,
        [0_u8; 4],
        [0xFF_u8; 8],
    ]
}

#[test]
fn the_first_revision_nests_its_devices() {
    let module = NestedMemoryModule {
        flags: MemoryDeviceFlags {
            is_top_level: false,
            is_physical: true,
            persistence: MemoryPersistence::Persistent,
        },
        identifier: 5,
        size_megabytes: 16_384,
        management_handle: 0x1101,
    };
    let (domains, modules) = ([3, 4], [module]);
    let controllers = [
        NestedMemoryController {
            flags: MemoryDeviceFlags {
                is_physical: true,
                ..MemoryDeviceFlags::default()
            },
            read_latency_nanoseconds: 80,
            write_latency_nanoseconds: 90,
            read_megabytes_per_second: 12_800,
            write_megabytes_per_second: 6_400,
            access_size: 64,
            access_alignment: 8,
            domains: List::new(&domains),
            modules: List::new(&modules),
        },
        NestedMemoryController::default(),
    ];
    let devices = [
        NestedMemoryDevice::Socket(NestedMemorySocket {
            flags: MemoryDeviceFlags {
                is_top_level: true,
                ..MemoryDeviceFlags::default()
            },
            identifier: 7,
            controllers: List::new(&controllers),
        }),
        NestedMemoryDevice::Module(NestedMemoryModule {
            flags: MemoryDeviceFlags {
                is_top_level: true,
                is_physical: true,
                ..MemoryDeviceFlags::default()
            },
            identifier: 0,
            size_megabytes: u32::MAX,
            management_handle: u32::MAX,
        }),
    ];
    let expected = NestedMemoryTopology {
        devices: List::new(&devices),
    };
    assert_table(&expected, &seal(*b"PMTT", 1, &nested_topology()));
}

#[test]
fn nested_devices_stay_inside_their_parents() {
    let foreign = Error::SignatureMismatch;
    let end = Error::UnexpectedEnd { position: 112 };
    for (position, value, controllers, module) in [
        (16, 1, [None, None], None),
        (16, 2, [Some(foreign), None], None),
        (78, 52, [None, Some(end)], None),
        (56, 1, [None, None], Some(foreign)),
    ] {
        let mut content = nested_topology();
        content[position] = value;
        let bytes = seal(*b"PMTT", 1, &content);
        let table = Table::<NestedMemoryTopology<'_>>::parse(&bytes).unwrap();
        let mut devices = table.content.devices.iter();
        let Some(Ok(NestedMemoryDevice::Socket(socket))) = devices.next() else {
            panic!("no socket");
        };
        let failures: Vec<_> = socket.controllers.iter().map(Result::err).collect();
        assert_eq!(failures, controllers);
        for controller in socket.controllers.iter().flatten() {
            let failures = controller.modules.iter().filter_map(Result::err);
            assert!(failures.eq(module.filter(|_| !controller.modules.is_empty())));
        }
        let last = devices.next().unwrap().unwrap();
        assert!(matches!(last, NestedMemoryDevice::Module(_)));
        assert_eq!(devices.next(), None);
    }
}

#[test]
fn revisions_never_read_each_other() {
    let nested = seal(*b"PMTT", 1, &nested_topology());
    let listed = seal(*b"PMTT", 2, &content([16; 3]));
    let unsupported = Err(Error::Unsupported);
    let as_list = |bytes| Table::<MemoryTopology<'_>>::parse(bytes).map(drop);
    let as_nest = |bytes| Table::<NestedMemoryTopology<'_>>::parse(bytes).map(drop);
    assert_eq!((as_list(&nested), as_nest(&nested)), (unsupported, Ok(())));
    assert_eq!((as_list(&listed), as_nest(&listed)), (Ok(()), unsupported));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        MemoryPersistence: u8 {
            Volatile = 0,
            Mixed = 1,
            Persistent = 2,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        MemoryDeviceFlags {
            is_top_level = 0,
            is_physical = 1,
            persistence = 2..=3,
        }
    }
}
