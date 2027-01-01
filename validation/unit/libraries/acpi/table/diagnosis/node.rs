// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the Arm error source table, one node of every kind included.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::foundation::text::FixedText;
use acpi::table::diagnosis::node::{
    CacheResource, ErrorNode, ErrorNodes, ExpressNode, GenericResource, InterfaceFlags,
    InterfaceKind, InterfaceRegisters, InterruptControllerInterface, InterruptControllerNode,
    MemoryManagementUnitNode, MemoryNode, NodeComponent, NodeInterface, NodeInterrupt,
    NodeInterruptFlags, NodeInterruptKind, ProcessorNode, ProcessorNodeFlags, ProcessorResource,
    ProxyNode, RecordMasks, TranslationBufferResource, VendorHardware, VendorNode,
};

use crate::{assert_encoding, assert_table, codes, encode, positions, refuse, seal, wire};

const REGISTERS: InterfaceRegisters = InterfaceRegisters {
    device: 1,
    processor_affinity: 2,
    error_group: 3,
    fault_injection: 4,
    interrupt_configuration: 5,
};

const INTERRUPT: NodeInterrupt = NodeInterrupt {
    kind: NodeInterruptKind::ErrorRecovery,
    flags: NodeInterruptFlags {
        is_level_triggered: true,
    },
    interrupt: 77,
    translation_identifier: 6,
};

fn interface(masks: &[u64], registers: Option<InterfaceRegisters>) -> NodeInterface<'_> {
    NodeInterface {
        kind: InterfaceKind::MemoryMapped,
        flags: InterfaceFlags {
            is_shared: true,
            has_interrupt_configuration: true,
            ..InterfaceFlags::default()
        },
        address: 0x8000,
        first_record: 1,
        record_count: 2,
        masks: RecordMasks {
            implemented: List::new(masks),
            reporting: List::new(masks),
            addressing: List::new(masks),
        },
        registers,
    }
}

fn encoded_interface(format: u8, masks: &[u64], has_registers: bool) -> Vec<u8> {
    let mut bytes = wire![
        [1_u8, format, 0, 0],
        0b100_0001_u32,
        0x8000_u64,
        1_u32,
        2_u32
    ];
    for mask in [masks; 3].concat() {
        bytes.extend(mask.to_le_bytes());
    }
    if has_registers {
        bytes.extend(wire![1_u32, 2_u32, 3_u64, 4_u64, 5_u64]);
    }
    bytes
}

fn encoded_node(kind: u8, component: &[u8]) -> Vec<u8> {
    let interface = encoded_interface(0, &[9], false);
    let start = u32::try_from(44 + component.len()).unwrap();
    wire![
        kind,
        u16::try_from(44 + component.len() + interface.len() + 12).unwrap(),
        0_u8,
        44_u32,
        start,
        start + 48,
        1_u32,
        100_u64,
        0_u64,
        200_u64,
        component.to_vec(),
        interface,
        [1_u8, 0, 0, 1],
        77_u32,
        [6_u8, 0, 0, 0],
    ]
}

#[test]
fn every_kind_of_node_survives_the_trip() {
    let processor = ProcessorNode {
        processor: 11,
        flags: ProcessorNodeFlags {
            is_global: false,
            is_shared: true,
        },
        revision: 1,
        affinity: 12,
        resource: ProcessorResource::Cache(CacheResource { cache: 13 }),
    };
    let vendor = VendorNode {
        hardware: VendorHardware::Text(FixedText::new(*b"VEND0001")),
        unique_identifier: 14,
        data: [15; 16],
    };
    assert_encoding(&vendor, &wire![b"VEND0001", 14_u32, [15_u8; 16]]);
    let between = Reader::new(&[0; 25]).read::<VendorNode>();
    assert_eq!(between, Err(Error::UnexpectedEnd { position: 12 }));
    let components = [
        NodeComponent::Processor(processor),
        NodeComponent::Processor(ProcessorNode {
            resource: ProcessorResource::TranslationBuffer(TranslationBufferResource { level: 2 }),
            ..processor
        }),
        NodeComponent::Processor(ProcessorNode {
            resource: ProcessorResource::Generic(GenericResource { data: 3 }),
            ..processor
        }),
        NodeComponent::Memory(MemoryNode {
            proximity_domain: 4,
        }),
        NodeComponent::MemoryManagementUnit(MemoryManagementUnitNode {
            translation_node: 5,
            subcomponent: 6,
        }),
        NodeComponent::Vendor(vendor),
        NodeComponent::Vendor(VendorNode {
            hardware: VendorHardware::Compressed(0x1234),
            ..vendor
        }),
        NodeComponent::InterruptController(InterruptControllerNode {
            interface: InterruptControllerInterface::Redistributor,
            instance: 7,
        }),
        NodeComponent::Express(ExpressNode {
            translation_node: 8,
        }),
        NodeComponent::Proxy(ProxyNode { address: 9 }),
        NodeComponent::Unknown {
            kind: 0x40,
            data: b"mystery",
        },
    ];
    let masks = [9];
    let interrupts = [INTERRUPT];
    let nodes = components.map(|component| ErrorNode {
        timestamp_rate: 100,
        injection_rate: 200,
        component,
        interface: interface(&masks, None),
        interrupts: List::new(&interrupts),
    });
    let processor = |kind: u8| wire![11_u32, [kind, 0, 0b10, 1], 12_u64];
    let content = wire![
        encoded_node(0, &wire![processor(0), 13_u32, 0_u32]),
        encoded_node(0, &wire![processor(1), 2_u32, 0_u32]),
        encoded_node(0, &wire![processor(2), 3_u32]),
        encoded_node(1, &wire![4_u32]),
        encoded_node(2, &wire![5_u32, 6_u32]),
        encoded_node(3, &wire![b"VEND0001", 14_u32, [15_u8; 16]]),
        encoded_node(3, &wire![0x1234_u32, 14_u32, [15_u8; 16]]),
        encoded_node(4, &wire![2_u32, 7_u32]),
        encoded_node(5, &wire![8_u32]),
        encoded_node(6, &wire![9_u64]),
        encoded_node(0x40, b"mystery"),
    ];
    let expected = ErrorNodes {
        nodes: List::new(&nodes),
    };
    assert_table(&expected, &seal(*b"AEST", 2, &content));
}

#[test]
fn interfaces_come_in_three_formats() {
    let masks: Vec<u64> = (1..=14).collect();
    for (format, count) in [(0, 1), (1, 4), (2, 14)] {
        let masks = &masks[..count];
        let bytes = encoded_interface(format, masks, true);
        assert_encoding(&interface(masks, Some(REGISTERS)), &bytes);
        assert_encoding(
            &interface(masks, None),
            &encoded_interface(format, masks, false),
        );
    }
    let bytes = encoded_interface(3, &masks, true);
    let outcome = Reader::new(&bytes).read::<NodeInterface<'_>>();
    assert_eq!(outcome, Err(Error::InvalidStructure { position: 24 }));
    assert_eq!(
        refuse(&interface(&masks[..2], None)),
        Error::ValueOutOfRange
    );
    let mut uneven = interface(&masks[..4], None);
    uneven.masks.addressing = List::new(&masks[..1]);
    assert_eq!(refuse(&uneven), Error::ValueOutOfRange);
}

#[test]
fn a_node_without_interrupts_has_no_offset_for_them() {
    let masks = [9];
    let node = ErrorNode {
        component: NodeComponent::Memory(MemoryNode {
            proximity_domain: 4,
        }),
        interface: interface(&masks, Some(REGISTERS)),
        ..ErrorNode::default()
    };
    let bytes = encode(&node);
    assert_eq!(bytes[12..20], [0; 8]);
    assert_encoding(&node, &bytes);
    let mut equal = bytes;
    equal.copy_within(8..12, 12);
    assert_eq!(Reader::new(&equal).read(), Ok(node));
}

#[test]
fn every_name_has_its_code() {
    codes! {
        InterruptControllerInterface: u32 {
            Processor = 0,
            Distributor = 1,
            Redistributor = 2,
            TranslationService = 3,
        }
        InterfaceKind: u8 {
            SystemRegister = 0,
            MemoryMapped = 1,
            SingleRecordMemoryMapped = 2,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        InterfaceFlags {
            is_shared = 0,
            clears_details = 1,
            has_device = 2,
            has_affinity = 3,
            has_error_group = 4,
            has_fault_injection = 5,
            has_interrupt_configuration = 6,
        }
    }
}
