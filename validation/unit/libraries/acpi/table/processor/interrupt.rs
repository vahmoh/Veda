// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the multiple interrupt controller table: every structure of every architecture.

use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::foundation::text::Text;
use acpi::table::processor::interrupt::{
    AdvancedPlatformController, BridgeInputOutputController, CoherencyFlags, ControllerFlags,
    CoreController, ExtendedInputOutputController, ExtendedLocalController,
    ExtendedLocalNonMaskable, ExternalController, GenericDistributor, GenericEfficiency,
    GenericMessageFlags, GenericMessageFrame, GenericProcessor, GenericProcessorFlags,
    GenericRedistributor, GenericRouting, GenericRoutingService, GenericTranslationFrame,
    GenericTranslationService, GenericTranslator, GenericVersion, GenericVirtualization,
    HartController, HyperTransportController, IncomingMessageController, InputOutputController,
    InterruptController, InterruptControllers, InterruptSignal, LegacyInputOutputController,
    LocalAddressOverride, LocalController, LocalNonMaskable, LowPinCountController,
    MessageController, MultiprocessorWakeup, NonMaskableSource, PlatformInterrupt,
    PlatformLevelController, PlatformSource, PlatformSourceFlags, ProcessorAvailability,
    RoutingFlags, SignalPolarity, SignalTrigger, SourceOverride, StreamlinedInputOutputController,
    StreamlinedLocalController, WakeupCommand, WakeupMailbox,
};

use crate::{assert_encoding, assert_table, codes, positions, seal, wire};

const ENABLED: ProcessorAvailability = ProcessorAvailability {
    is_enabled: true,
    can_be_enabled: false,
};

const LEVEL_LOW: InterruptSignal = InterruptSignal {
    polarity: SignalPolarity::ActiveLow,
    trigger: SignalTrigger::Level,
};

const EDGE_HIGH: InterruptSignal = InterruptSignal {
    polarity: SignalPolarity::ActiveHigh,
    trigger: SignalTrigger::Edge,
};

fn check(controllers: &[InterruptController<'_>], structures: &[u8]) {
    let expected = InterruptControllers {
        local_address: 0xFEE0_0000,
        flags: ControllerFlags {
            has_legacy_controllers: true,
        },
        controllers: List::new(controllers),
    };
    let content = wire![0xFEE0_0000_u32, 1_u32, structures.to_vec()];
    let bytes = seal(*b"APIC", 7, &content);
    let mut reader = Reader::new(&bytes);
    let table: acpi::table::system::header::Table<InterruptControllers<'_>> =
        reader.read().unwrap();
    assert_eq!(table.content, expected);
    assert_eq!(crate::encode(&table.content), crate::encode(&expected));
}

#[test]
fn an_empty_table_is_a_table() {
    let content = [0; 8];
    assert_table(
        &InterruptControllers::default(),
        &seal(*b"APIC", 7, &content),
    );
}

#[test]
fn legacy_interrupts_have_routes() {
    let entry = |bus, source, interrupt, signal| {
        InterruptController::SourceOverride(SourceOverride {
            bus,
            source,
            interrupt,
            signal,
        })
    };
    let silent = InterruptSignal::default();
    let falling = InterruptSignal {
        polarity: SignalPolarity::ActiveLow,
        trigger: SignalTrigger::BusDefault,
    };
    let controllers = [
        entry(1, 0, 30, EDGE_HIGH),
        entry(0, 0, 2, silent),
        entry(0, 0, 3, LEVEL_LOW),
        entry(0, 9, 11, silent),
        entry(0, 10, 10, falling),
        entry(0, 11, 27, LEVEL_LOW),
    ];
    let table = InterruptControllers {
        controllers: List::new(&controllers),
        ..InterruptControllers::default()
    };
    assert_eq!(InterruptSignal::LEGACY, EDGE_HIGH);
    assert_eq!(InterruptSignal::SYSTEM_CONTROL, LEVEL_LOW);
    let falling_edge = InterruptSignal {
        trigger: SignalTrigger::Edge,
        ..falling
    };
    for (source, usual, interrupt, signal) in [
        (0, EDGE_HIGH, 2, EDGE_HIGH),
        (1, EDGE_HIGH, 1, EDGE_HIGH),
        (9, LEVEL_LOW, 11, LEVEL_LOW),
        (10, EDGE_HIGH, 10, falling_edge),
        (11, EDGE_HIGH, 27, LEVEL_LOW),
        (15, LEVEL_LOW, 15, LEVEL_LOW),
    ] {
        let expected = SourceOverride {
            bus: 0,
            source,
            interrupt,
            signal,
        };
        assert_eq!(table.route(source, usual), expected);
    }
}

#[test]
fn personal_computers_are_described() {
    let controllers = [
        InterruptController::Local(LocalController {
            processor: 1,
            identifier: 2,
            availability: ENABLED,
        }),
        InterruptController::InputOutput(InputOutputController {
            identifier: 3,
            address: 0xFEC0_0000,
            first_interrupt: 24,
        }),
        InterruptController::SourceOverride(SourceOverride {
            bus: 0,
            source: 9,
            interrupt: 20,
            signal: LEVEL_LOW,
        }),
        InterruptController::NonMaskableSource(NonMaskableSource {
            signal: EDGE_HIGH,
            interrupt: 2,
        }),
        InterruptController::LocalNonMaskable(LocalNonMaskable {
            processor: 0xFF,
            signal: InterruptSignal::default(),
            line: 1,
        }),
        InterruptController::LocalAddressOverride(LocalAddressOverride {
            address: 0x1_FEE0_0000,
        }),
        InterruptController::ExtendedLocal(ExtendedLocalController {
            identifier: 0x100,
            availability: ProcessorAvailability {
                is_enabled: false,
                can_be_enabled: true,
            },
            processor: 0x200,
        }),
        InterruptController::ExtendedLocalNonMaskable(ExtendedLocalNonMaskable {
            signal: EDGE_HIGH,
            processor: u32::MAX,
            line: 1,
        }),
        InterruptController::MultiprocessorWakeup(MultiprocessorWakeup {
            version: 0,
            mailbox_address: 0x7000,
            reset_vector: None,
        }),
        InterruptController::MultiprocessorWakeup(MultiprocessorWakeup {
            version: 1,
            mailbox_address: 0x7000,
            reset_vector: Some(0x8000),
        }),
    ];
    let structures = wire![
        [0_u8, 8, 1, 2],
        1_u32,
        [1_u8, 12, 3, 0],
        0xFEC0_0000_u32,
        24_u32,
        [2_u8, 10, 0, 9],
        20_u32,
        0xF_u16,
        [3_u8, 8],
        5_u16,
        2_u32,
        [4_u8, 6, 0xFF, 0, 0, 1],
        [5_u8, 12, 0, 0],
        0x1_FEE0_0000_u64,
        [9_u8, 16, 0, 0],
        0x100_u32,
        2_u32,
        0x200_u32,
        [10_u8, 12, 5, 0],
        u32::MAX,
        [1_u8, 0, 0, 0],
        [16_u8, 16, 0, 0],
        0_u32,
        0x7000_u64,
        [16_u8, 24, 1, 0],
        0_u32,
        0x7000_u64,
        0x8000_u64,
    ];
    check(&controllers, &structures);
}

#[test]
fn streamlined_controllers_are_described() {
    let controllers = [
        InterruptController::StreamlinedInputOutput(StreamlinedInputOutputController {
            identifier: 1,
            first_interrupt: 16,
            address: 0xFED0_0000,
        }),
        InterruptController::StreamlinedLocal(StreamlinedLocalController {
            processor: 1,
            identifier: 2,
            extended_identifier: 3,
            availability: ENABLED,
            unique_number: Some(4),
            unique_text: Some(Text::from("CPU4")),
        }),
        InterruptController::StreamlinedLocal(StreamlinedLocalController {
            processor: 5,
            identifier: 6,
            extended_identifier: 7,
            availability: ENABLED,
            unique_number: None,
            unique_text: None,
        }),
        InterruptController::PlatformSource(PlatformSource {
            signal: LEVEL_LOW,
            kind: PlatformInterrupt::CorrectedError,
            processor: 1,
            processor_extended: 2,
            vector: 0x30,
            interrupt: 21,
            flags: PlatformSourceFlags {
                overrides_processor: true,
            },
        }),
    ];
    let structures = wire![
        [6_u8, 16, 1, 0],
        16_u32,
        0xFED0_0000_u64,
        [7_u8, 21, 1, 2, 3, 0, 0, 0],
        1_u32,
        4_u32,
        b"CPU4\0",
        [7_u8, 12, 5, 6, 7, 0, 0, 0],
        1_u32,
        [8_u8, 16, 0xF, 0, 3, 1, 2, 0x30],
        21_u32,
        1_u32,
    ];
    check(&controllers, &structures);
}

fn encoded_generic_controllers() -> Vec<u8> {
    let common = wire![1_u32, 2_u32, 0x11_u32, 3_u32, 4_u32, 5_u64, 6_u64];
    wire![
        [11_u8, 40, 0, 0],
        common.clone(),
        [11_u8, 88, 0, 0],
        common,
        7_u64,
        8_u64,
        9_u32,
        10_u64,
        11_u64,
        [12_u8, 0],
        13_u16,
        14_u16,
        15_u16,
        16_u32,
        [12_u8, 24, 0, 0],
        1_u32,
        2_u64,
        3_u32,
        [3_u8, 0, 0, 0],
        [13_u8, 24, 0, 0],
        1_u32,
        2_u64,
        1_u32,
        3_u16,
        4_u16,
        [14_u8, 16, 1, 0],
        1_u64,
        2_u32,
        [15_u8, 20, 0, 0],
        1_u32,
        2_u64,
        0_u32,
        [28_u8, 32, 5, 0],
        1_u32,
        1_u32,
        0_u32,
        2_u64,
        3_u64,
        [29_u8, 16, 1, 0],
        1_u32,
        2_u64,
        [30_u8, 24, 0, 0],
        1_u32,
        2_u32,
        0_u32,
        3_u64,
    ]
}

#[test]
fn generic_controllers_are_described() {
    let first = GenericProcessor {
        interface: 1,
        processor: 2,
        flags: GenericProcessorFlags {
            is_enabled: true,
            has_incoherent_redistributor: true,
            ..GenericProcessorFlags::default()
        },
        parking_version: 3,
        performance_interrupt: 4,
        parked_address: 5,
        address: 6,
        virtualization: None,
        efficiency: None,
        trace_interrupt: None,
        routing: None,
    };
    let last = GenericProcessor {
        virtualization: Some(GenericVirtualization {
            guest_address: 7,
            control_address: 8,
            maintenance_interrupt: 9,
            redistributor_address: 10,
            multiprocessor_affinity: 11,
        }),
        efficiency: Some(GenericEfficiency {
            class: 12,
            profiling_interrupt: 13,
        }),
        trace_interrupt: Some(14),
        routing: Some(GenericRouting {
            interface_affinity: 15,
            service: 16,
        }),
        ..first
    };
    let controllers = [
        InterruptController::GenericProcessor(first),
        InterruptController::GenericProcessor(last),
        InterruptController::GenericDistributor(GenericDistributor {
            identifier: 1,
            address: 2,
            first_interrupt: 3,
            version: GenericVersion::Third,
        }),
        InterruptController::GenericMessageFrame(GenericMessageFrame {
            identifier: 1,
            address: 2,
            flags: GenericMessageFlags {
                overrides_registers: true,
            },
            interrupt_count: 3,
            first_interrupt: 4,
        }),
        InterruptController::GenericRedistributor(GenericRedistributor {
            flags: CoherencyFlags {
                is_incoherent: true,
            },
            address: 1,
            length: 2,
        }),
        InterruptController::GenericTranslator(GenericTranslator {
            flags: CoherencyFlags::default(),
            identifier: 1,
            address: 2,
        }),
        InterruptController::GenericRoutingService(GenericRoutingService {
            version: GenericVersion::Fifth,
            identifier: 1,
            flags: RoutingFlags {
                is_incoherent: true,
            },
            configuration_address: 2,
            pending_address: 3,
        }),
        InterruptController::GenericTranslationService(GenericTranslationService {
            flags: CoherencyFlags {
                is_incoherent: true,
            },
            identifier: 1,
            address: 2,
        }),
        InterruptController::GenericTranslationFrame(GenericTranslationFrame {
            service: 1,
            identifier: 2,
            address: 3,
        }),
    ];
    let structures = encoded_generic_controllers();
    check(&controllers, &structures);
}

#[test]
fn loongson_controllers_are_described() {
    let controllers = [
        InterruptController::Core(CoreController {
            processor: 1,
            core: 2,
            availability: ENABLED,
            ..CoreController::default()
        }),
        InterruptController::LegacyInputOutput(LegacyInputOutputController {
            address: 1,
            size: 2,
            cascade_vectors: [3, 4],
            first_cascade_map: 5,
            second_cascade_map: 6,
            ..LegacyInputOutputController::default()
        }),
        InterruptController::HyperTransport(HyperTransportController {
            address: 1,
            size: 2,
            cascade_vectors: [3, 4, 5, 6, 7, 8, 9, 10],
            ..HyperTransportController::default()
        }),
        InterruptController::ExtendedInputOutput(ExtendedInputOutputController {
            cascade_vector: 1,
            node: 2,
            node_map: 3,
            ..ExtendedInputOutputController::default()
        }),
        InterruptController::Message(MessageController {
            message_address: 1,
            first_vector: 2,
            vector_count: 3,
            ..MessageController::default()
        }),
        InterruptController::BridgeInputOutput(BridgeInputOutputController {
            address: 1,
            size: 2,
            identifier: 3,
            first_interrupt: 4,
            ..BridgeInputOutputController::default()
        }),
        InterruptController::LowPinCount(LowPinCountController {
            address: 1,
            size: 2,
            cascade_vector: 3,
            ..LowPinCountController::default()
        }),
    ];
    let structures = wire![
        [17_u8, 15, 1],
        1_u32,
        2_u32,
        1_u32,
        [18_u8, 23, 1],
        1_u64,
        2_u16,
        [3_u8, 4],
        5_u32,
        6_u32,
        [19_u8, 21, 1],
        1_u64,
        2_u16,
        [3_u8, 4, 5, 6, 7, 8, 9, 10],
        [20_u8, 13, 1, 1, 2],
        3_u64,
        [21_u8, 19, 1],
        1_u64,
        2_u32,
        3_u32,
        [22_u8, 17, 1],
        1_u64,
        2_u16,
        3_u16,
        4_u16,
        [23_u8, 14, 1],
        1_u64,
        2_u16,
        3_u8,
    ];
    check(&controllers, &structures);
}

#[test]
fn hart_controllers_are_described() {
    let controllers = [
        InterruptController::Hart(HartController {
            availability: ENABLED,
            hart: 1,
            processor: 2,
            external_controller: ExternalController {
                context: 3,
                controller: 0x12,
            },
            message_address: 4,
            message_size: 5,
            ..HartController::default()
        }),
        InterruptController::IncomingMessage(IncomingMessageController {
            supervisor_identities: 1,
            guest_identities: 2,
            guest_index_bits: 3,
            hart_index_bits: 4,
            group_index_bits: 5,
            group_index_shift: 6,
            ..IncomingMessageController::default()
        }),
        InterruptController::AdvancedPlatform(AdvancedPlatformController {
            identifier: 1,
            hardware_identifier: *b"RSCV0002",
            delivery_controllers: 2,
            source_count: 3,
            first_interrupt: 4,
            address: 5,
            size: 6,
            ..AdvancedPlatformController::default()
        }),
        InterruptController::PlatformLevel(PlatformLevelController {
            identifier: 1,
            hardware_identifier: *b"RSCV0001",
            source_count: 2,
            maximum_priority: 3,
            size: 4,
            address: 5,
            first_interrupt: 6,
            ..PlatformLevelController::default()
        }),
        InterruptController::Unknown {
            kind: 0x80,
            data: &[0x80, 4, 1, 2],
        },
    ];
    let structures = wire![
        [24_u8, 36, 1, 0],
        1_u32,
        1_u64,
        2_u32,
        0x1200_0003_u32,
        4_u64,
        5_u32,
        [25_u8, 16, 1, 0],
        0_u32,
        1_u16,
        2_u16,
        [3_u8, 4, 5, 6],
        [26_u8, 36, 1, 1],
        0_u32,
        b"RSCV0002",
        2_u16,
        3_u16,
        4_u32,
        5_u64,
        6_u32,
        [27_u8, 36, 1, 1],
        b"RSCV0001",
        2_u16,
        3_u16,
        0_u32,
        4_u32,
        5_u64,
        6_u32,
        [0x80_u8, 4, 1, 2],
    ];
    check(&controllers, &structures);
}

#[test]
fn the_wakeup_mailbox_is_shared_memory() {
    let mailbox = WakeupMailbox {
        command: WakeupCommand::WakeUp,
        controller: 7,
        wakeup_vector: 0x9000,
    };
    assert_encoding(&mailbox, &wire![1_u16, 0_u16, 7_u32, 0x9000_u64]);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        PlatformInterrupt: u8 {
            Management = 1,
            Initialization = 2,
            CorrectedError = 3,
        }
        GenericVersion: u8 {
            Undiscovered = 0,
            First = 1,
            Second = 2,
            Third = 3,
            Fourth = 4,
            Fifth = 5,
        }
        WakeupCommand: u16 {
            None = 0,
            WakeUp = 1,
            Test = 2,
        }
    }
}

#[test]
fn every_field_has_its_place() {
    positions! {
        InterruptSignal {
            polarity = 0..=1,
            trigger = 2..=3,
        }
        GenericProcessorFlags {
            is_enabled = 0,
            is_performance_edge_triggered = 1,
            is_maintenance_edge_triggered = 2,
            can_be_enabled = 3,
            has_incoherent_redistributor = 4,
        }
        ExternalController {
            context = 0..=15,
            controller = 24..=31,
        }
    }
}
