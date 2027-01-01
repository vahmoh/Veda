// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the translation graph on Arm: every node, its mappings, its offsets and its references.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::foundation::text::Text;
use acpi::foundation::writer::Writer;
use acpi::table::device::translation::{
    AllocationHints, CacheCoherency, ExtendedTranslationUnit, ExtendedTranslationUnitFlags,
    ExtendedTranslationUnitModel, GlobalInterrupts, HardwareUpdateOverride, IdentifierMapping,
    IdentifierMappingFlags, InterruptTranslators, InterruptWireBridge, MemoryAccessFlags,
    MemoryAccessProperties, NamedTranslationDevice, NamedTranslationDeviceFlags,
    ProcessIdentifierCapabilities, ReservedMemoryAttribute, ReservedMemoryRange,
    RootComplexCapabilities, RootComplexFlags, TranslationComponent, TranslationInterrupt,
    TranslationInterruptFlags, TranslationMonitor, TranslationNode, TranslationReservedMemory,
    TranslationReservedMemoryFlags, TranslationRootComplex, TranslationTopology, TranslationUnit,
    TranslationUnitFlags, TranslationUnitModel,
};
use acpi::table::system::header::Table;

use crate::{assert_encoding, assert_table, codes, encode, positions, seal, wire};

const ACCESS: MemoryAccessProperties = MemoryAccessProperties {
    coherency: CacheCoherency::Coherent,
    hints: AllocationHints {
        is_transient: false,
        allocates_on_write: true,
        allocates_on_read: true,
        overrides_device: false,
    },
    flags: MemoryAccessFlags {
        has_coherent_path: true,
        is_cacheable: true,
        can_become_cacheable: false,
    },
};

const MAPPING: IdentifierMapping = IdentifierMapping {
    first_input: 0,
    count_less_one: 0xFFFF,
    first_output: 0,
    output: 48,
    flags: IdentifierMappingFlags { is_single: false },
};

const fn node<'data>(
    identifier: u32,
    component: TranslationComponent<'data>,
    mappings: &'data [IdentifierMapping],
) -> TranslationNode<'data> {
    TranslationNode {
        revision: 1,
        identifier,
        component,
        mappings: List::new(mappings),
    }
}

const fn interrupt(interrupt: u32) -> TranslationInterrupt {
    TranslationInterrupt {
        interrupt,
        flags: TranslationInterruptFlags {
            is_edge_triggered: true,
        },
    }
}

fn head(kind: u8, length: u16, identifier: u32, mappings: u32, offset: u32) -> Vec<u8> {
    wire![kind, length, 1_u8, identifier, mappings, offset]
}

fn mapping() -> Vec<u8> {
    wire![0_u32, 0xFFFF_u32, 0_u32, 48_u32, 0_u32]
}

const UNIT: ExtendedTranslationUnit = ExtendedTranslationUnit {
    address: 0x2B40_0000,
    flags: ExtendedTranslationUnitFlags {
        overrides_coherency: true,
        hardware_update: HardwareUpdateOverride::AccessAndDirtyFlags,
        has_domain: true,
        has_device_mapping: true,
    },
    translation_registers_address: 1,
    model: ExtendedTranslationUnitModel::Generic,
    event_interrupt: 2,
    page_request_interrupt: 3,
    error_interrupt: 4,
    synchronization_interrupt: 5,
    domain: Some(6),
    device_mapping_index: Some(1),
};

fn encoded_nodes() -> Vec<u8> {
    wire![
        head(0, 28, 0, 0, 0),
        2_u32,
        7_u32,
        8_u32,
        head(1, 60, 1, 1, 40),
        0xB_u32,
        [1_u8, 0, 0, 0, 6, 0, 0, 3],
        48_u8,
        b"\\_SB.GPU0\0",
        [0_u8; 1],
        mapping(),
        head(2, 60, 2, 1, 40),
        [1_u8, 0, 0, 0, 6, 0, 0, 3],
        5_u32,
        1_u32,
        64_u8,
        20_u16,
        0_u8,
        1_u32,
        mapping(),
        head(4, 88, 3, 1, 68),
        0x2B40_0000_u64,
        0x1D_u32,
        0_u32,
        1_u64,
        0_u32,
        2_u32,
        3_u32,
        4_u32,
        5_u32,
        6_u32,
        1_u32,
        mapping(),
    ]
}

fn encoded_rare_nodes() -> Vec<u8> {
    wire![
        head(3, 100, 4, 0, 0),
        0x7FB0_0000_u64,
        0x1_0000_u64,
        3_u32,
        3_u32,
        60_u32,
        2_u32,
        76_u32,
        1_u32,
        92_u32,
        100_u32,
        1_u32,
        101_u32,
        1_u32,
        102_u32,
        1_u32,
        103_u32,
        1_u32,
        104_u32,
        1_u32,
        head(5, 40, 5, 0, 0),
        1_u64,
        2_u32,
        76_u32,
        3_u64,
        head(6, 68, 6, 1, 48),
        0x15_u32,
        1_u32,
        28_u32,
        0x8000_0000_u64,
        0x10_0000_u64,
        0_u32,
        mapping(),
        head(7, 36, 7, 0, 0),
        0x3000_0000_u64,
        2_u16,
        b"\\_SB.WI\0",
        [0_u8; 2],
        head(9, 20, 8, 0, 0),
        b"data",
    ]
}

const LEGACY_UNIT: TranslationUnit<'static> = TranslationUnit {
    address: 0x7FB0_0000,
    length: 0x1_0000,
    model: TranslationUnitModel::CoreLink500,
    flags: TranslationUnitFlags {
        has_distributed_maintenance: true,
        walks_coherently: true,
    },
    global_interrupts: GlobalInterrupts {
        fault: interrupt(100),
        configuration_fault: interrupt(101),
    },
    context_interrupts: List::new(&[interrupt(102), interrupt(103)]),
    performance_interrupts: List::new(&[interrupt(104)]),
};

fn check(test: impl FnOnce(&TranslationTopology<'_>, &[u8])) {
    let mappings = [MAPPING];
    let identifiers = [7, 8];
    let ranges = [ReservedMemoryRange {
        address: 0x8000_0000,
        length: 0x10_0000,
    }];
    let nodes = [
        node(
            0,
            TranslationComponent::InterruptTranslators(InterruptTranslators {
                identifiers: List::new(&identifiers),
            }),
            &[],
        ),
        node(
            1,
            TranslationComponent::NamedDevice(NamedTranslationDevice {
                flags: NamedTranslationDeviceFlags {
                    can_stall: true,
                    process_identifier_size: 5,
                },
                access: ACCESS,
                address_size: 48,
                path: Text::from("\\_SB.GPU0"),
            }),
            &mappings,
        ),
        node(
            2,
            TranslationComponent::RootComplex(TranslationRootComplex {
                access: ACCESS,
                capabilities: RootComplexCapabilities {
                    has_translation_services: true,
                    has_page_requests: false,
                    forwards_process_identifiers: true,
                },
                segment: 1,
                address_size: 64,
                process_identifiers: ProcessIdentifierCapabilities { maximum_size: 20 },
                flags: Some(RootComplexFlags {
                    has_process_identifiers: true,
                }),
            }),
            &mappings,
        ),
        node(3, TranslationComponent::ExtendedUnit(UNIT), &mappings),
        node(4, TranslationComponent::Unit(LEGACY_UNIT), &[]),
        node(
            5,
            TranslationComponent::PerformanceMonitor(TranslationMonitor {
                first_page: 1,
                overflow_interrupt: 2,
                node: 76,
                second_page: Some(3),
            }),
            &[],
        ),
        node(
            6,
            TranslationComponent::ReservedMemory(TranslationReservedMemory {
                flags: TranslationReservedMemoryFlags {
                    can_be_remapped: true,
                    is_privileged: false,
                    attribute: ReservedMemoryAttribute::WriteBack,
                },
                ranges: List::new(&ranges),
            }),
            &mappings,
        ),
        node(
            7,
            TranslationComponent::WireBridge(InterruptWireBridge {
                address: 0x3000_0000,
                index: 2,
                path: Text::from("\\_SB.WI"),
            }),
            &[],
        ),
        node(
            8,
            TranslationComponent::Unknown {
                kind: 9,
                data: b"data",
            },
            &[],
        ),
    ];
    let expected = TranslationTopology {
        nodes: List::new(&nodes),
    };
    let content = wire![9_u32, 48_u32, 0_u32, encoded_nodes(), encoded_rare_nodes(),];
    test(&expected, &seal(*b"IORT", 7, &content));
}

#[test]
fn every_node_survives_the_trip() {
    check(|expected, bytes| assert_table(expected, bytes));
}

#[test]
fn mappings_refer_to_nodes() {
    check(|expected, bytes| {
        let table = Table::<TranslationTopology<'_>>::parse(bytes).unwrap();
        for topology in [*expected, table.content] {
            let device = topology.nodes.iter().nth(1).unwrap().unwrap();
            let mapping = device.mappings.iter().next().unwrap().unwrap();
            let translators = topology.resolve(mapping.output).unwrap();
            assert_eq!(translators.identifier, 0);
            assert_eq!(topology.references().nth(1), Some(Ok(76)));
            assert_eq!(topology.resolve(76), Ok(device));
            assert_eq!(topology.resolve(47), Err(Error::IndexOutOfBounds));
        }
    });
}

#[test]
fn nodes_stay_where_references_expect_them() {
    let translators = InterruptTranslators {
        identifiers: List::new(&[3]),
    };
    let mappings = [IdentifierMapping {
        output: 52,
        ..MAPPING
    }];
    let group = TranslationComponent::InterruptTranslators(translators);
    let nodes = [
        node(0, group, &[]),
        node(
            1,
            TranslationComponent::InterruptTranslators(translators),
            &mappings,
        ),
    ];
    let padded = |offset: u32, padding: &[u8]| {
        let nodes = [encode(&nodes[0]), encode(&nodes[1])].concat();
        seal(*b"IORT", 7, &wire![2_u32, offset, 0_u32, padding, nodes])
    };
    let bytes = padded(52, &[0; 4]);
    let table = Table::<TranslationTopology<'_>>::parse(&bytes).unwrap();
    assert_table(&table.content, &bytes);
    let origin = table.content.references().next();
    assert_eq!(origin, Some(Ok(mappings[0].output)));
    assert_eq!(table.content.resolve(52), Ok(nodes[0]));
    let bytes = padded(44, &[]);
    let table = Table::<TranslationTopology<'_>>::parse(&bytes).unwrap();
    let mut measure = Writer::measuring();
    assert_eq!(measure.write(&table.content), Err(Error::Unsupported));
}

#[test]
fn a_topology_without_nodes_needs_no_place() {
    for (count, offset) in [(0_u32, 40_u32), (0, 50), (0, u32::MAX), (9, 52), (9, 0)] {
        let bytes = seal(*b"IORT", 7, &wire![count, offset, 0_u32, 0_u32]);
        let table = Table::<TranslationTopology<'_>>::parse(&bytes).unwrap();
        assert_eq!(table.content.nodes.iter().flatten().count(), 0);
        assert_eq!(encode(&table.content), wire![count, 0_u32, 0_u32]);
    }
}

#[test]
fn old_units_lack_the_last_fields() {
    let old = ExtendedTranslationUnit {
        domain: None,
        device_mapping_index: None,
        ..UNIT
    };
    let node = node(0, TranslationComponent::ExtendedUnit(old), &[]);
    let bytes = encode(&node);
    assert_eq!(bytes.len(), 60);
    assert_encoding(&node, &bytes);
}

#[test]
fn interrupts_may_stand_behind_the_mappings() {
    let bytes = wire![
        head(3, 96, 0, 1, 60),
        0_u64,
        0_u64,
        0_u32,
        0_u32,
        80_u32,
        0_u32,
        0_u32,
        0_u32,
        0_u32,
        mapping(),
        100_u32,
        1_u32,
        101_u32,
        1_u32,
    ];
    let node: TranslationNode<'_> = Reader::new(&bytes).read().unwrap();
    let TranslationComponent::Unit(unit) = node.component else {
        panic!("{node:?}");
    };
    assert_eq!(unit.global_interrupts.configuration_fault, interrupt(101));
    assert_eq!(node.mappings.iter().next(), Some(Ok(MAPPING)));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        TranslationUnitModel: u32 {
            First = 0,
            Second = 1,
            CoreLink400 = 2,
            CoreLink500 = 3,
            CoreLink401 = 4,
            ThunderX = 5,
        }
        HardwareUpdateOverride: u8 {
            None = 0,
            AccessFlag = 1,
            AccessAndDirtyFlags = 2,
        }
        ExtendedTranslationUnitModel: u32 {
            Generic = 0,
            HiSilicon161 = 1,
            Cavium99 = 2,
        }
        ReservedMemoryAttribute: u8 {
            StrictDevice = 0,
            EarlyDevice = 1,
            ReorderedDevice = 2,
            GatheredDevice = 3,
            Uncached = 4,
            WriteBack = 5,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        IdentifierMappingFlags {
            is_single = 0,
        }
        AllocationHints {
            is_transient = 0,
            allocates_on_write = 1,
            allocates_on_read = 2,
            overrides_device = 3,
        }
        MemoryAccessFlags {
            has_coherent_path = 0,
            is_cacheable = 1,
            can_become_cacheable = 2,
        }
        NamedTranslationDeviceFlags {
            can_stall = 0,
            process_identifier_size = 1..=5,
        }
        ProcessIdentifierCapabilities {
            maximum_size = 0..=4,
        }
        TranslationReservedMemoryFlags {
            can_be_remapped = 0,
            is_privileged = 1,
            attribute = 2..=9,
        }
    }
}
