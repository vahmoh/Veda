// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The multiple interrupt controller table (MADT) of processors and interrupt controllers.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::text::Text;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

const LEGACY_BUS: u8 = 0;

record! {
    pub struct InterruptControllers<'data> {
        local_address: u32,
        flags: ControllerFlags,
        controllers: List<'data, InterruptController<'data>>,
    }
}

impl<'data> Description<'data> for InterruptControllers<'data> {
    const SIGNATURE: [u8; 4] = *b"APIC";
    const REVISION: u8 = 7;
}

impl InterruptControllers<'_> {
    #[must_use]
    pub fn route(&self, source: u8, usual: InterruptSignal) -> SourceOverride {
        let mut overrides = self.controllers.iter().filter_map(|entry| match entry {
            Ok(InterruptController::SourceOverride(entry)) => Some(entry),
            _ => None,
        });
        let route = overrides.find(|entry| entry.bus == LEGACY_BUS && entry.source == source);
        let mut route = route.unwrap_or_else(|| SourceOverride {
            bus: LEGACY_BUS,
            source,
            interrupt: source.into(),
            signal: usual,
        });
        if route.signal.polarity == SignalPolarity::BusDefault {
            route.signal.polarity = usual.polarity;
        }
        if route.signal.trigger == SignalTrigger::BusDefault {
            route.signal.trigger = usual.trigger;
        }
        route
    }
}

bits! {
    pub struct ControllerFlags: u32 {
        has_legacy_controllers: bool = 0,
    }
}

tagged! {
    pub enum InterruptController<'data> in Frame<u8, 0, u8> {
        Local(LocalController) = 0,
        InputOutput(InputOutputController) = 1,
        SourceOverride(SourceOverride) = 2,
        NonMaskableSource(NonMaskableSource) = 3,
        LocalNonMaskable(LocalNonMaskable) = 4,
        LocalAddressOverride(LocalAddressOverride) = 5,
        StreamlinedInputOutput(StreamlinedInputOutputController) = 6,
        StreamlinedLocal(StreamlinedLocalController<'data>) = 7,
        PlatformSource(PlatformSource) = 8,
        ExtendedLocal(ExtendedLocalController) = 9,
        ExtendedLocalNonMaskable(ExtendedLocalNonMaskable) = 10,
        GenericProcessor(GenericProcessor) = 11,
        GenericDistributor(GenericDistributor) = 12,
        GenericMessageFrame(GenericMessageFrame) = 13,
        GenericRedistributor(GenericRedistributor) = 14,
        GenericTranslator(GenericTranslator) = 15,
        MultiprocessorWakeup(MultiprocessorWakeup) = 16,
        Core(CoreController) = 17,
        LegacyInputOutput(LegacyInputOutputController) = 18,
        HyperTransport(HyperTransportController) = 19,
        ExtendedInputOutput(ExtendedInputOutputController) = 20,
        Message(MessageController) = 21,
        BridgeInputOutput(BridgeInputOutputController) = 22,
        LowPinCount(LowPinCountController) = 23,
        Hart(HartController) = 24,
        IncomingMessage(IncomingMessageController) = 25,
        AdvancedPlatform(AdvancedPlatformController) = 26,
        PlatformLevel(PlatformLevelController) = 27,
        GenericRoutingService(GenericRoutingService) = 28,
        GenericTranslationService(GenericTranslationService) = 29,
        GenericTranslationFrame(GenericTranslationFrame) = 30,
    }
}

bits! {
    pub struct ProcessorAvailability: u32 {
        is_enabled: bool = 0,
        can_be_enabled: bool = 1,
    }
}

bits! {
    pub struct InterruptSignal: u16 {
        polarity: SignalPolarity = 0..=1,
        trigger: SignalTrigger = 2..=3,
    }
}

impl InterruptSignal {
    pub const LEGACY: Self = Self {
        polarity: SignalPolarity::ActiveHigh,
        trigger: SignalTrigger::Edge,
    };
    pub const SYSTEM_CONTROL: Self = Self {
        polarity: SignalPolarity::ActiveLow,
        trigger: SignalTrigger::Level,
    };
}

enumeration! {
    pub enum SignalPolarity: u8 {
        BusDefault = 0,
        ActiveHigh = 1,
        ActiveLow = 3,
    }
}

enumeration! {
    pub enum SignalTrigger: u8 {
        BusDefault = 0,
        Edge = 1,
        Level = 3,
    }
}

record! {
    pub struct LocalController {
        _: 2,
        processor: u8,
        identifier: u8,
        availability: ProcessorAvailability,
    }
}

record! {
    pub struct InputOutputController {
        _: 2,
        identifier: u8,
        _: 1,
        address: u32,
        first_interrupt: u32,
    }
}

record! {
    pub struct SourceOverride {
        _: 2,
        bus: u8,
        source: u8,
        interrupt: u32,
        signal: InterruptSignal,
    }
}

record! {
    pub struct NonMaskableSource {
        _: 2,
        signal: InterruptSignal,
        interrupt: u32,
    }
}

record! {
    pub struct LocalNonMaskable {
        _: 2,
        processor: u8,
        signal: InterruptSignal,
        line: u8,
    }
}

record! {
    pub struct LocalAddressOverride {
        _: 4,
        address: u64,
    }
}

record! {
    pub struct StreamlinedInputOutputController {
        _: 2,
        identifier: u8,
        _: 1,
        first_interrupt: u32,
        address: u64,
    }
}

record! {
    pub struct StreamlinedLocalController<'data> {
        _: 2,
        processor: u8,
        identifier: u8,
        extended_identifier: u8,
        _: 3,
        availability: ProcessorAvailability,
        unique_number: Option<u32>,
        unique_text: Option<Text<'data>>,
    }
}

record! {
    pub struct PlatformSource {
        _: 2,
        signal: InterruptSignal,
        kind: PlatformInterrupt,
        processor: u8,
        processor_extended: u8,
        vector: u8,
        interrupt: u32,
        flags: PlatformSourceFlags,
    }
}

enumeration! {
    pub enum PlatformInterrupt: u8 {
        Management = 1,
        Initialization = 2,
        CorrectedError = 3,
    }
}

bits! {
    pub struct PlatformSourceFlags: u32 {
        overrides_processor: bool = 0,
    }
}

record! {
    pub struct ExtendedLocalController {
        _: 4,
        identifier: u32,
        availability: ProcessorAvailability,
        processor: u32,
    }
}

record! {
    pub struct ExtendedLocalNonMaskable {
        _: 2,
        signal: InterruptSignal,
        processor: u32,
        line: u8,
        _: 3,
    }
}

record! {
    pub struct GenericProcessor {
        _: 4,
        interface: u32,
        processor: u32,
        flags: GenericProcessorFlags,
        parking_version: u32,
        performance_interrupt: u32,
        parked_address: u64,
        address: u64,
        virtualization: Option<GenericVirtualization>,
        efficiency: Option<GenericEfficiency>,
        trace_interrupt: Option<u16>,
        routing: Option<GenericRouting>,
    }
}

bits! {
    pub struct GenericProcessorFlags: u32 {
        is_enabled: bool = 0,
        is_performance_edge_triggered: bool = 1,
        is_maintenance_edge_triggered: bool = 2,
        can_be_enabled: bool = 3,
        has_incoherent_redistributor: bool = 4,
    }
}

record! {
    pub struct GenericVirtualization {
        guest_address: u64,
        control_address: u64,
        maintenance_interrupt: u32,
        redistributor_address: u64,
        multiprocessor_affinity: u64,
    }
}

record! {
    pub struct GenericEfficiency {
        class: u8,
        _: 1,
        profiling_interrupt: u16,
    }
}

record! {
    pub struct GenericRouting {
        interface_affinity: u16,
        service: u32,
    }
}

record! {
    pub struct GenericDistributor {
        _: 4,
        identifier: u32,
        address: u64,
        first_interrupt: u32,
        version: GenericVersion,
        _: 3,
    }
}

enumeration! {
    pub enum GenericVersion: u8 {
        Undiscovered = 0,
        First = 1,
        Second = 2,
        Third = 3,
        Fourth = 4,
        Fifth = 5,
    }
}

record! {
    pub struct GenericMessageFrame {
        _: 4,
        identifier: u32,
        address: u64,
        flags: GenericMessageFlags,
        interrupt_count: u16,
        first_interrupt: u16,
    }
}

bits! {
    pub struct GenericMessageFlags: u32 {
        overrides_registers: bool = 0,
    }
}

bits! {
    pub struct CoherencyFlags: u8 {
        is_incoherent: bool = 0,
    }
}

record! {
    pub struct GenericRedistributor {
        _: 2,
        flags: CoherencyFlags,
        _: 1,
        address: u64,
        length: u32,
    }
}

record! {
    pub struct GenericTranslator {
        _: 2,
        flags: CoherencyFlags,
        _: 1,
        identifier: u32,
        address: u64,
        _: 4,
    }
}

record! {
    pub struct MultiprocessorWakeup {
        _: 2,
        version: u16,
        _: 4,
        mailbox_address: u64,
        reset_vector: Option<u64>,
    }
}

record! {
    pub struct WakeupMailbox {
        command: WakeupCommand,
        _: 2,
        controller: u32,
        wakeup_vector: u64,
    }
}

enumeration! {
    pub enum WakeupCommand: u16 {
        None = 0,
        WakeUp = 1,
        Test = 2,
    }
}

record! {
    pub struct CoreController {
        _: 2,
        version: u8 = 1,
        processor: u32,
        core: u32,
        availability: ProcessorAvailability,
    }
}

record! {
    pub struct LegacyInputOutputController {
        _: 2,
        version: u8 = 1,
        address: u64,
        size: u16,
        cascade_vectors: [u8; 2],
        first_cascade_map: u32,
        second_cascade_map: u32,
    }
}

record! {
    pub struct HyperTransportController {
        _: 2,
        version: u8 = 1,
        address: u64,
        size: u16,
        cascade_vectors: [u8; 8],
    }
}

record! {
    pub struct ExtendedInputOutputController {
        _: 2,
        version: u8 = 1,
        cascade_vector: u8,
        node: u8,
        node_map: u64,
    }
}

record! {
    pub struct MessageController {
        _: 2,
        version: u8 = 1,
        message_address: u64,
        first_vector: u32,
        vector_count: u32,
    }
}

record! {
    pub struct BridgeInputOutputController {
        _: 2,
        version: u8 = 1,
        address: u64,
        size: u16,
        identifier: u16,
        first_interrupt: u16,
    }
}

record! {
    pub struct LowPinCountController {
        _: 2,
        version: u8 = 1,
        address: u64,
        size: u16,
        cascade_vector: u8,
    }
}

record! {
    pub struct HartController {
        _: 2,
        version: u8 = 1,
        _: 1,
        availability: ProcessorAvailability,
        hart: u64,
        processor: u32,
        external_controller: ExternalController,
        message_address: u64,
        message_size: u32,
    }
}

bits! {
    pub struct ExternalController: u32 {
        context: u16 = 0..=15,
        controller: u8 = 24..=31,
    }
}

record! {
    pub struct IncomingMessageController {
        _: 2,
        version: u8 = 1,
        _: 1,
        _: 4,
        supervisor_identities: u16,
        guest_identities: u16,
        guest_index_bits: u8,
        hart_index_bits: u8,
        group_index_bits: u8,
        group_index_shift: u8,
    }
}

record! {
    pub struct AdvancedPlatformController {
        _: 2,
        version: u8 = 1,
        identifier: u8,
        _: 4,
        hardware_identifier: [u8; 8],
        delivery_controllers: u16,
        source_count: u16,
        first_interrupt: u32,
        address: u64,
        size: u32,
    }
}

record! {
    pub struct PlatformLevelController {
        _: 2,
        version: u8 = 1,
        identifier: u8,
        hardware_identifier: [u8; 8],
        source_count: u16,
        maximum_priority: u16,
        _: 4,
        size: u32,
        address: u64,
        first_interrupt: u32,
    }
}

record! {
    pub struct GenericRoutingService {
        _: 2,
        version: GenericVersion,
        _: 1,
        identifier: u32,
        flags: RoutingFlags,
        _: 4,
        configuration_address: u64,
        pending_address: u64,
    }
}

bits! {
    pub struct RoutingFlags: u32 {
        is_incoherent: bool = 0,
    }
}

record! {
    pub struct GenericTranslationService {
        _: 2,
        flags: CoherencyFlags,
        _: 1,
        identifier: u32,
        address: u64,
    }
}

record! {
    pub struct GenericTranslationFrame {
        _: 4,
        service: u32,
        identifier: u32,
        _: 4,
        address: u64,
    }
}
