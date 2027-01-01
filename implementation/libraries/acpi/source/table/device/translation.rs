// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The input-output remapping table (IORT), a graph of devices and translation units on Arm.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::list::List;
use crate::foundation::record::{Body, Span, record};
use crate::foundation::text::Text;
use crate::foundation::variant::variants;
use crate::table::system::header::{Content, Description};

const NODES_POSITION: usize = 48;

record! {
    pub struct TranslationTopology<'data> in Content {
        let count: u32 = nodes,
        let offset: u32 = at nodes,
        _: 4,
        nodes: List<'data, TranslationNode<'data>>[count .. fixed at offset],
    }
}

impl<'data> Description<'data> for TranslationTopology<'data> {
    const SIGNATURE: [u8; 4] = *b"IORT";
    const REVISION: u8 = 7;
}

impl<'data> TranslationTopology<'data> {
    pub fn resolve(&self, reference: u32) -> Result<TranslationNode<'data>> {
        self.nodes.resolve(reference, NODES_POSITION)
    }

    pub fn references(&self) -> impl Iterator<Item = Result<u32>> + use<'data> {
        self.nodes.references(NODES_POSITION)
    }
}

record! {
    pub struct TranslationNode<'data> in Span<u16, 1> {
        let kind: u8 = component,
        _: 2,
        revision: u8,
        identifier: u32,
        let mapping_count: u32 = mappings,
        let mapping_offset: u32 = at mappings,
        component: TranslationComponent<'data>[kind until mapping_offset],
        _: align 4,
        mappings: List<'data, IdentifierMapping>[mapping_count at mapping_offset],
    }
}

variants! {
    pub enum TranslationComponent<'data> {
        InterruptTranslators(InterruptTranslators<'data>) = 0,
        NamedDevice(NamedTranslationDevice<'data>) = 1,
        RootComplex(TranslationRootComplex) = 2,
        Unit(TranslationUnit<'data>) = 3,
        ExtendedUnit(ExtendedTranslationUnit) = 4,
        PerformanceMonitor(TranslationMonitor) = 5,
        ReservedMemory(TranslationReservedMemory<'data>) = 6,
        WireBridge(InterruptWireBridge<'data>) = 7,
    }
}

record! {
    pub struct IdentifierMapping {
        first_input: u32,
        count_less_one: u32,
        first_output: u32,
        output: u32,
        flags: IdentifierMappingFlags,
    }
}

bits! {
    pub struct IdentifierMappingFlags: u32 {
        is_single: bool = 0,
    }
}

record! {
    pub struct InterruptTranslators<'data> {
        let count: u32 = identifiers,
        identifiers: List<'data, u32>[count],
    }
}

record! {
    pub struct MemoryAccessProperties {
        coherency: CacheCoherency,
        hints: AllocationHints,
        _: 2,
        flags: MemoryAccessFlags,
    }
}

enumeration! {
    pub enum CacheCoherency: u32 {
        Incoherent = 0,
        Coherent = 1,
    }
}

bits! {
    pub struct AllocationHints: u8 {
        is_transient: bool = 0,
        allocates_on_write: bool = 1,
        allocates_on_read: bool = 2,
        overrides_device: bool = 3,
    }
}

bits! {
    pub struct MemoryAccessFlags: u8 {
        has_coherent_path: bool = 0,
        is_cacheable: bool = 1,
        can_become_cacheable: bool = 2,
    }
}

record! {
    pub struct NamedTranslationDevice<'data> {
        flags: NamedTranslationDeviceFlags,
        access: MemoryAccessProperties,
        address_size: u8,
        path: Text<'data>,
    }
}

bits! {
    pub struct NamedTranslationDeviceFlags: u32 {
        can_stall: bool = 0,
        process_identifier_size: u8 = 1..=5,
    }
}

record! {
    pub struct TranslationRootComplex {
        access: MemoryAccessProperties,
        capabilities: RootComplexCapabilities,
        segment: u32,
        address_size: u8,
        process_identifiers: ProcessIdentifierCapabilities,
        _: 1,
        flags: Option<RootComplexFlags>,
    }
}

bits! {
    pub struct RootComplexCapabilities: u32 {
        has_translation_services: bool = 0,
        has_page_requests: bool = 1,
        forwards_process_identifiers: bool = 2,
    }
}

bits! {
    pub struct ProcessIdentifierCapabilities: u16 {
        maximum_size: u8 = 0..=4,
    }
}

bits! {
    pub struct RootComplexFlags: u32 {
        has_process_identifiers: bool = 0,
    }
}

record! {
    pub struct TranslationUnit<'data> in Body<16> {
        address: u64,
        length: u64,
        model: TranslationUnitModel,
        flags: TranslationUnitFlags,
        let global_offset: u32 = at global_interrupts,
        let context_count: u32 = context_interrupts,
        let context_offset: u32 = at context_interrupts,
        let performance_count: u32 = performance_interrupts,
        let performance_offset: u32 = at performance_interrupts,
        global_interrupts: GlobalInterrupts[at global_offset],
        context_interrupts: List<'data, TranslationInterrupt>[context_count at context_offset],
        performance_interrupts:
            List<'data, TranslationInterrupt>[performance_count at performance_offset],
    }
}

enumeration! {
    pub enum TranslationUnitModel: u32 {
        First = 0,
        Second = 1,
        CoreLink400 = 2,
        CoreLink500 = 3,
        CoreLink401 = 4,
        ThunderX = 5,
    }
}

bits! {
    pub struct TranslationUnitFlags: u32 {
        has_distributed_maintenance: bool = 0,
        walks_coherently: bool = 1,
    }
}

record! {
    pub struct GlobalInterrupts {
        fault: TranslationInterrupt,
        configuration_fault: TranslationInterrupt,
    }
}

record! {
    pub struct TranslationInterrupt {
        interrupt: u32,
        flags: TranslationInterruptFlags,
    }
}

bits! {
    pub struct TranslationInterruptFlags: u32 {
        is_edge_triggered: bool = 0,
    }
}

record! {
    pub struct ExtendedTranslationUnit {
        address: u64,
        flags: ExtendedTranslationUnitFlags,
        _: 4,
        translation_registers_address: u64,
        model: ExtendedTranslationUnitModel,
        event_interrupt: u32,
        page_request_interrupt: u32,
        error_interrupt: u32,
        synchronization_interrupt: u32,
        domain: Option<u32>,
        device_mapping_index: Option<u32>,
    }
}

bits! {
    pub struct ExtendedTranslationUnitFlags: u32 {
        overrides_coherency: bool = 0,
        hardware_update: HardwareUpdateOverride = 1..=2,
        has_domain: bool = 3,
        has_device_mapping: bool = 4,
    }
}

enumeration! {
    pub enum HardwareUpdateOverride: u8 {
        None = 0,
        AccessFlag = 1,
        AccessAndDirtyFlags = 2,
    }
}

enumeration! {
    pub enum ExtendedTranslationUnitModel: u32 {
        Generic = 0,
        HiSilicon161 = 1,
        Cavium99 = 2,
    }
}

record! {
    pub struct TranslationMonitor {
        first_page: u64,
        overflow_interrupt: u32,
        node: u32,
        second_page: Option<u64>,
    }
}

record! {
    pub struct TranslationReservedMemory<'data> in Body<16> {
        flags: TranslationReservedMemoryFlags,
        let count: u32 = ranges,
        let offset: u32 = at ranges,
        ranges: List<'data, ReservedMemoryRange>[count at offset],
    }
}

bits! {
    pub struct TranslationReservedMemoryFlags: u32 {
        can_be_remapped: bool = 0,
        is_privileged: bool = 1,
        attribute: ReservedMemoryAttribute = 2..=9,
    }
}

enumeration! {
    pub enum ReservedMemoryAttribute: u8 {
        StrictDevice = 0,
        EarlyDevice = 1,
        ReorderedDevice = 2,
        GatheredDevice = 3,
        Uncached = 4,
        WriteBack = 5,
    }
}

record! {
    pub struct ReservedMemoryRange {
        address: u64,
        length: u64,
        _: 4,
    }
}

record! {
    pub struct InterruptWireBridge<'data> {
        address: u64,
        index: u16,
        path: Text<'data>,
    }
}
