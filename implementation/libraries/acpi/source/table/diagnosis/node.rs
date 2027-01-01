// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The Arm error source table (AEST), which describes the error nodes of a system.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{Layout, Selected};
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::{Body, Span, record};
use crate::foundation::text::FixedText;
use crate::foundation::variant::variants;
use crate::foundation::writer::Writer;
use crate::table::system::header::Description;

const MASKS_PER_FORMAT: [u64; 3] = [1, 4, 14];
const SHORT_VENDOR_LENGTH: usize = 24;

record! {
    pub struct ErrorNodes<'data> {
        nodes: List<'data, ErrorNode<'data>>,
    }
}

impl<'data> Description<'data> for ErrorNodes<'data> {
    const SIGNATURE: [u8; 4] = *b"AEST";
    const REVISION: u8 = 2;
}

record! {
    pub struct ErrorNode<'data> in Span<u16, 1> {
        let kind: u8 = component,
        _: 3,
        let component_offset: u32 = at component,
        let interface_offset: u32 = at interface,
        let interrupt_offset: u32 = at interrupts,
        let interrupt_count: u32 = interrupts,
        timestamp_rate: u64,
        _: 8,
        injection_rate: u64,
        component: NodeComponent<'data>[kind at component_offset .. interface_offset],
        interface: NodeInterface<'data>[at interface_offset .. interrupt_offset],
        interrupts: List<'data, NodeInterrupt>[interrupt_count at interrupt_offset],
    }
}

variants! {
    pub enum NodeComponent<'data> {
        Processor(ProcessorNode<'data>) = 0,
        Memory(MemoryNode) = 1,
        MemoryManagementUnit(MemoryManagementUnitNode) = 2,
        Vendor(VendorNode) = 3,
        InterruptController(InterruptControllerNode) = 4,
        Express(ExpressNode) = 5,
        Proxy(ProxyNode) = 6,
    }
}

record! {
    pub struct ProcessorNode<'data> in Body {
        processor: u32,
        let kind: u8 = resource,
        _: 1,
        flags: ProcessorNodeFlags,
        revision: u8,
        affinity: u64,
        resource: ProcessorResource<'data>[kind],
    }
}

bits! {
    pub struct ProcessorNodeFlags: u8 {
        is_global: bool = 0,
        is_shared: bool = 1,
    }
}

variants! {
    pub enum ProcessorResource<'data> {
        Cache(CacheResource) = 0,
        TranslationBuffer(TranslationBufferResource) = 1,
        Generic(GenericResource) = 2,
    }
}

record! {
    pub struct CacheResource {
        cache: u32,
        _: 4,
    }
}

record! {
    pub struct TranslationBufferResource {
        level: u32,
        _: 4,
    }
}

record! {
    pub struct GenericResource {
        data: u32,
    }
}

record! {
    pub struct MemoryNode {
        proximity_domain: u32,
    }
}

record! {
    pub struct MemoryManagementUnitNode {
        translation_node: u32,
        subcomponent: u32,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VendorNode {
    pub hardware: VendorHardware,
    pub unique_identifier: u32,
    pub data: [u8; 16],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VendorHardware {
    Compressed(u32),
    Text(FixedText<8>),
}

impl Default for VendorHardware {
    fn default() -> Self {
        Self::Text(FixedText::default())
    }
}

impl Layout<'_> for VendorNode {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let mut ahead = reader.clone();
        let hardware = if reader.remaining().len() <= SHORT_VENDOR_LENGTH {
            VendorHardware::Compressed(ahead.read()?)
        } else {
            VendorHardware::Text(ahead.read()?)
        };
        let node = Self {
            hardware,
            unique_identifier: ahead.read()?,
            data: ahead.read()?,
        };
        *reader = ahead;
        Ok(node)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        match &self.hardware {
            VendorHardware::Compressed(identifier) => writer.write(identifier)?,
            VendorHardware::Text(identifier) => writer.write(identifier)?,
        }
        writer.write(&self.unique_identifier)?;
        writer.write(&self.data)
    }
}

record! {
    pub struct InterruptControllerNode {
        interface: InterruptControllerInterface,
        instance: u32,
    }
}

enumeration! {
    pub enum InterruptControllerInterface: u32 {
        Processor = 0,
        Distributor = 1,
        Redistributor = 2,
        TranslationService = 3,
    }
}

record! {
    pub struct ExpressNode {
        translation_node: u32,
    }
}

record! {
    pub struct ProxyNode {
        address: u64,
    }
}

record! {
    pub struct NodeInterface<'data> in Body {
        kind: InterfaceKind,
        let format: u8 = masks,
        _: 2,
        flags: InterfaceFlags,
        address: u64,
        first_record: u32,
        record_count: u32,
        masks: RecordMasks<'data>[format],
        registers: Option<InterfaceRegisters>,
    }
}

enumeration! {
    pub enum InterfaceKind: u8 {
        SystemRegister = 0,
        MemoryMapped = 1,
        SingleRecordMemoryMapped = 2,
    }
}

bits! {
    pub struct InterfaceFlags: u32 {
        is_shared: bool = 0,
        clears_details: bool = 1,
        has_device: bool = 2,
        has_affinity: bool = 3,
        has_error_group: bool = 4,
        has_fault_injection: bool = 5,
        has_interrupt_configuration: bool = 6,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecordMasks<'data> {
    pub implemented: List<'data, u64>,
    pub reporting: List<'data, u64>,
    pub addressing: List<'data, u64>,
}

impl<'data> Selected<'data> for RecordMasks<'data> {
    fn selector(&self) -> Result<u64> {
        let count = self.implemented.selector()?;
        let is_uniform =
            self.reporting.selector()? == count && self.addressing.selector()? == count;
        let formats = (0..).zip(MASKS_PER_FORMAT);
        let mut matching = formats.filter(|(_, masks)| is_uniform && *masks == count);
        let (format, _) = matching.next().ok_or(Error::ValueOutOfRange)?;
        Ok(format)
    }

    fn decode_selected(reader: &mut Reader<'data>, selector: u64) -> Result<Self> {
        let mut formats = (0..).zip(MASKS_PER_FORMAT);
        let format = formats.find(|(format, _)| *format == selector);
        let (_, count) = format.ok_or_else(|| reader.invalid_structure())?;
        let mut ahead = reader.clone();
        let masks = Self {
            implemented: List::decode_selected(&mut ahead, count)?,
            reporting: List::decode_selected(&mut ahead, count)?,
            addressing: List::decode_selected(&mut ahead, count)?,
        };
        *reader = ahead;
        Ok(masks)
    }

    fn encode_selected(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&self.implemented)?;
        writer.write(&self.reporting)?;
        writer.write(&self.addressing)
    }
}

record! {
    pub struct InterfaceRegisters {
        device: u32,
        processor_affinity: u32,
        error_group: u64,
        fault_injection: u64,
        interrupt_configuration: u64,
    }
}

record! {
    pub struct NodeInterrupt {
        kind: NodeInterruptKind,
        _: 2,
        flags: NodeInterruptFlags,
        interrupt: u32,
        translation_identifier: u8,
        _: 3,
    }
}

enumeration! {
    pub enum NodeInterruptKind: u8 {
        FaultHandling = 0,
        ErrorRecovery = 1,
    }
}

bits! {
    pub struct NodeInterruptFlags: u8 {
        is_level_triggered: bool = 0,
    }
}
