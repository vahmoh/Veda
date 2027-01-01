// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The two debug port tables (DBGP and DBG2), which describe the ports a kernel debugger may use.

use crate::foundation::address::GenericAddress;
use crate::foundation::bits::enumeration;
use crate::foundation::error::Result;
use crate::foundation::layout::Layout;
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::{Span, record};
use crate::foundation::text::Text;
use crate::foundation::writer::Writer;
use crate::table::diagnosis::console::SerialInterface;
use crate::table::system::header::{Content, Description};

const SERIAL: u16 = 0x8000;
const FIRE_WIRE: u16 = 0x8001;
const UNIVERSAL_SERIAL_BUS: u16 = 0x8002;
const NETWORK: u16 = 0x8003;

record! {
    pub struct DebugPort {
        interface: SerialInterface,
        _: 3,
        register: GenericAddress,
    }
}

impl Description<'_> for DebugPort {
    const SIGNATURE: [u8; 4] = *b"DBGP";
    const REVISION: u8 = 1;
}

record! {
    pub struct DebugPorts<'data> in Content {
        let offset: u32 = at devices,
        let count: u32 = devices,
        devices: List<'data, DebugDevice<'data>>[count .. at offset],
    }
}

impl<'data> Description<'data> for DebugPorts<'data> {
    const SIGNATURE: [u8; 4] = *b"DBG2";
    const REVISION: u8 = 0;
}

record! {
    pub struct DebugDevice<'data> in Span<u16, 1> {
        revision: u8,
        _: 2,
        let register_count: u8 = registers,
        let name_length: u16 = name,
        let name_offset: u16 = at name,
        let data_length: u16 = data,
        let data_offset: u16 = at data,
        interface: DebugInterface,
        _: 2,
        let register_offset: u16 = at registers,
        let size_offset: u16 = at sizes,
        registers: List<'data, GenericAddress>[register_count at register_offset],
        sizes: List<'data, u32>[register_count at size_offset],
        name: Text<'data>[name_length at name_offset],
        data: &'data [u8][data_length at data_offset],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugInterface {
    Serial(SerialInterface),
    FireWire,
    UniversalSerialBus(UniversalSerialBusInterface),
    Network { vendor: u16 },
    Unknown { kind: u16, interface: u16 },
}

enumeration! {
    pub enum UniversalSerialBusInterface: u16 {
        ExtensibleHostController = 0,
        EnhancedHostController = 1,
    }
}

impl Default for DebugInterface {
    fn default() -> Self {
        Self::Serial(SerialInterface::default())
    }
}

impl Layout<'_> for DebugInterface {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let mut ahead = reader.clone();
        let kind: u16 = ahead.read()?;
        let interface: u16 = ahead.read()?;
        *reader = ahead;
        Ok(match (kind, u8::try_from(interface)) {
            (SERIAL, Ok(interface)) => Self::Serial(interface.into()),
            (FIRE_WIRE, Ok(0)) => Self::FireWire,
            (UNIVERSAL_SERIAL_BUS, _) => Self::UniversalSerialBus(interface.into()),
            (NETWORK, _) => Self::Network { vendor: interface },
            _ => Self::Unknown { kind, interface },
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        let (kind, interface) = match *self {
            Self::Serial(interface) => (SERIAL, u8::from(interface).into()),
            Self::FireWire => (FIRE_WIRE, 0),
            Self::UniversalSerialBus(interface) => (UNIVERSAL_SERIAL_BUS, interface.into()),
            Self::Network { vendor } => (NETWORK, vendor),
            Self::Unknown { kind, interface } => (kind, interface),
        };
        writer.write(&kind)?;
        writer.write(&interface)
    }
}
