// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the quality of service table: every way to name a resource and its details.

use acpi::foundation::address::{AccessSize, GenericAddress, PeripheralAddress};
use acpi::foundation::list::List;
use acpi::table::processor::quality::{
    DeviceIdentity, MemoryBandwidth, MemoryRangeIdentity, MemorySideCacheIdentity,
    PeripheralIdentity, ProcessorCacheIdentity, QualityController, QualityControllerFlags,
    QualityControllerKind, QualityDetails, QualityIdentity, QualityResource, ServiceQuality,
};

use crate::{assert_encoding, assert_table, positions, register, seal, wire};

const fn registers(address: u64) -> GenericAddress {
    GenericAddress {
        access: AccessSize::QuadWord,
        address,
        ..GenericAddress::ABSENT
    }
}

#[test]
fn controllers_share_out_resources() {
    let caches = [QualityResource {
        identity: QualityIdentity::ProcessorCache(ProcessorCacheIdentity { cache: 7 }),
        ..QualityResource::default()
    }];
    let memories = [
        QualityResource {
            vendor_flags: 0x80,
            identity: QualityIdentity::MemoryRange(MemoryRangeIdentity {
                proximity_domain: 1,
            }),
            details: QualityDetails::Memory(MemoryBandwidth {
                bytes_per_second_per_block: Some(1 << 30),
            }),
        },
        QualityResource {
            details: QualityDetails::Unknown {
                kind: 0x80,
                data: b"details",
            },
            ..QualityResource::default()
        },
    ];
    let controllers = [
        QualityController {
            kind: QualityControllerKind::Capacity,
            address: registers(0x0482_1000),
            resource_controls: 64,
            monitoring_controls: 256,
            flags: QualityControllerFlags::default(),
            resources: List::new(&caches),
        },
        QualityController {
            kind: QualityControllerKind::Bandwidth,
            address: registers(0x0482_8000),
            resource_controls: 64,
            monitoring_controls: 0,
            flags: QualityControllerFlags {
                allows_empty_allocations: true,
                vendor: 0x5A,
            },
            resources: List::new(&memories),
        },
    ];
    let content = wire![
        2_u32,
        [0_u8, 0, 44, 0],
        register(0, 0, 0, 4, 0x0482_1000),
        [64_u8, 0, 0, 1, 0, 0, 1, 0],
        [0_u8, 0, 20, 0, 0, 0, 0, 0],
        7_u32,
        0_u64,
        [1_u8, 0, 79, 0],
        register(0, 0, 0, 4, 0x0482_8000),
        [64_u8, 0, 0, 0, 1, 0x5A, 2, 0],
        [1_u8, 0, 28, 0, 0, 0x80, 0, 1],
        1_u32,
        0_u64,
        1_u64 << 30,
        [0x80_u8, 0, 27, 0, 0, 0, 0, 0],
        [0_u8; 12],
        b"details",
    ];
    let expected = ServiceQuality {
        controllers: List::new(&controllers),
    };
    assert_table(&expected, &seal(*b"RQSC", 1, &content));
}

#[test]
fn resources_have_five_kinds_of_names() {
    let identities = [
        (
            0_u8,
            QualityIdentity::ProcessorCache(ProcessorCacheIdentity { cache: 1 }),
            wire![1_u32, 0_u64],
        ),
        (
            1,
            QualityIdentity::MemoryRange(MemoryRangeIdentity {
                proximity_domain: 2,
            }),
            wire![2_u32, 0_u64],
        ),
        (
            2,
            QualityIdentity::MemorySideCache(MemorySideCacheIdentity {
                proximity_domain: 3,
                level: 4,
            }),
            wire![3_u32, 0_u32, 4_u32],
        ),
        (
            3,
            QualityIdentity::Device(DeviceIdentity {
                hardware_identifier: *b"RSCV0001",
                unique_identifier: 5,
            }),
            wire![b"RSCV0001", 5_u32],
        ),
        (
            4,
            QualityIdentity::Peripheral(PeripheralIdentity {
                address: PeripheralAddress {
                    function: 1,
                    device: 2,
                    bus: 3,
                },
                segment: 4,
            }),
            wire![0x0004_0311_u32, 0_u64],
        ),
        (
            0x80,
            QualityIdentity::Unknown {
                kind: 0x80,
                data: b"twelve bytes",
            },
            b"twelve bytes".to_vec(),
        ),
    ];
    for (kind, identity, bytes) in identities {
        let resource = QualityResource {
            identity,
            ..QualityResource::default()
        };
        let bytes = wire![[0_u8, 0, 20, 0, 0, 0, 0, kind], bytes];
        assert_encoding(&resource, &bytes);
    }
}

#[test]
fn memory_may_keep_its_bandwidth_secret() {
    let resource = QualityResource {
        details: QualityDetails::Memory(MemoryBandwidth::default()),
        ..QualityResource::default()
    };
    assert_encoding(&resource, &wire![[1_u8, 0, 20, 0], [0_u8; 16]]);
}

#[test]
fn every_field_has_its_place() {
    positions! {
        QualityControllerFlags {
            allows_empty_allocations = 0,
            vendor = 8..=15,
        }
    }
}
