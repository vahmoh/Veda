// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The system resource affinity table (SRAT), which fills the proximity domains.

use crate::foundation::address::PeripheralFunction;
use crate::foundation::bits::bits;
use crate::foundation::error::Result;
use crate::foundation::layout::Layout;
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged, variants};
use crate::foundation::writer::Writer;
use crate::table::system::header::Description;

record! {
    pub struct ResourceAffinity<'data> {
        _: u32 = 1,
        _: 8,
        structures: List<'data, AffinityStructure<'data>>,
    }
}

impl<'data> Description<'data> for ResourceAffinity<'data> {
    const SIGNATURE: [u8; 4] = *b"SRAT";
    const REVISION: u8 = 3;
}

tagged! {
    pub enum AffinityStructure<'data> in Frame<u8, 0, u8> {
        Local(LocalAffinity) = 0,
        Memory(MemoryAffinity) = 1,
        ExtendedLocal(ExtendedLocalAffinity) = 2,
        GenericProcessor(GenericProcessorAffinity) = 3,
        GenericTranslator(GenericTranslatorAffinity) = 4,
        Initiator(DeviceAffinity<'data>) = 5,
        Port(DeviceAffinity<'data>) = 6,
        Hart(HartAffinity) = 7,
    }
}

bits! {
    pub struct AffinityFlags: u32 {
        is_enabled: bool = 0,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalAffinity {
    pub domain: u32,
    pub controller: u8,
    pub extended_controller: u8,
    pub flags: AffinityFlags,
    pub clock_domain: u32,
}

record! {
    struct EncodedLocalAffinity {
        _: 2,
        lowest: u8,
        controller: u8,
        flags: AffinityFlags,
        extended_controller: u8,
        highest: [u8; 3],
        clock_domain: u32,
    }
}

impl Layout<'_> for LocalAffinity {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let encoded: EncodedLocalAffinity = reader.read()?;
        let [second, third, fourth] = encoded.highest;
        Ok(Self {
            domain: u32::from_le_bytes([encoded.lowest, second, third, fourth]),
            controller: encoded.controller,
            extended_controller: encoded.extended_controller,
            flags: encoded.flags,
            clock_domain: encoded.clock_domain,
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        let [lowest, highest @ ..] = self.domain.to_le_bytes();
        writer.write(&EncodedLocalAffinity {
            lowest,
            controller: self.controller,
            flags: self.flags,
            extended_controller: self.extended_controller,
            highest,
            clock_domain: self.clock_domain,
        })
    }
}

record! {
    pub struct MemoryAffinity {
        _: 2,
        domain: u32,
        _: 2,
        address: u64,
        length: u64,
        _: 4,
        flags: MemoryAffinityFlags,
        _: 8,
    }
}

bits! {
    pub struct MemoryAffinityFlags: u32 {
        is_enabled: bool = 0,
        is_hot_pluggable: bool = 1,
        is_persistent: bool = 2,
        has_specific_purpose: bool = 3,
    }
}

record! {
    pub struct ExtendedLocalAffinity {
        _: 4,
        domain: u32,
        controller: u32,
        flags: AffinityFlags,
        clock_domain: u32,
        _: 4,
    }
}

record! {
    pub struct GenericProcessorAffinity {
        _: 2,
        domain: u32,
        processor: u32,
        flags: AffinityFlags,
        clock_domain: u32,
    }
}

record! {
    pub struct GenericTranslatorAffinity {
        _: 2,
        domain: u32,
        _: 2,
        translator: u32,
    }
}

record! {
    pub struct DeviceAffinity<'data> {
        _: 3,
        let kind: u8 = device,
        domain: u32,
        device: DeviceHandle<'data>[kind within 16],
        flags: DeviceAffinityFlags,
        _: 4,
    }
}

variants! {
    pub enum DeviceHandle<'data> {
        Namespace(NamespaceHandle) = 0,
        Express(ExpressHandle) = 1,
    }
}

record! {
    pub struct NamespaceHandle {
        hardware_identifier: [u8; 8],
        unique_identifier: u32,
        _: 4,
    }
}

record! {
    pub struct ExpressHandle {
        segment: u16,
        bus: u8,
        function: PeripheralFunction,
        _: 12,
    }
}

bits! {
    pub struct DeviceAffinityFlags: u32 {
        is_enabled: bool = 0,
        has_architectural_transactions: bool = 1,
    }
}

record! {
    pub struct HartAffinity {
        _: 4,
        domain: u32,
        processor: u32,
        flags: AffinityFlags,
        clock_domain: u32,
    }
}
