// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Connections to serial buses: two-wire, peripheral interface, asynchronous and camera links.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::Result;
use crate::foundation::layout::Layout;
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::foundation::writer::Writer;
use crate::resource::source::Source;

const REVISION: u8 = 2;
const DATA_REVISION: u8 = 1;
const INTER_INTEGRATED_CIRCUIT: u8 = 1;
const PERIPHERAL_INTERFACE: u8 = 2;
const ASYNCHRONOUS_LINE: u8 = 3;
const CAMERA_INTERFACE: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SerialBus<'data> {
    pub revision: u8,
    pub flags: SerialFlags,
    pub protocol: SerialProtocol,
    pub protocol_revision: u8,
    pub vendor: &'data [u8],
    pub source: Source<'data>,
}

impl Default for SerialBus<'_> {
    fn default() -> Self {
        Self {
            revision: REVISION,
            flags: SerialFlags::default(),
            protocol: SerialProtocol::default(),
            protocol_revision: DATA_REVISION,
            vendor: &[],
            source: Source::default(),
        }
    }
}

bits! {
    pub struct SerialFlags: u8 {
        is_device_initiated: bool = 0,
        is_consumer: bool = 1,
        is_shared: bool = 2,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SerialProtocol {
    InterIntegratedCircuit(InterIntegratedCircuit),
    PeripheralInterface(PeripheralInterface),
    AsynchronousLine(AsynchronousLine),
    CameraInterface(CameraInterface),
    Unknown { kind: u8, flags: u16 },
}

impl Default for SerialProtocol {
    fn default() -> Self {
        Self::InterIntegratedCircuit(InterIntegratedCircuit::default())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InterIntegratedCircuit {
    pub addressing: Addressing,
    pub target: SerialTarget,
}

bits! {
    pub struct Addressing: u16 {
        is_ten_bit: bool = 0,
        legacy_register: u8 = 8..=15,
    }
}

record! {
    pub struct SerialTarget {
        hertz: u32,
        address: u16,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PeripheralInterface {
    pub wiring: Wiring,
    pub timing: PeripheralTiming,
}

bits! {
    pub struct Wiring: u16 {
        is_three_wire: bool = 0,
        is_selected_high: bool = 1,
    }
}

record! {
    pub struct PeripheralTiming {
        hertz: u32,
        data_bits: u8,
        phase: ClockPhase,
        polarity: ClockPolarity,
        selection: u16,
    }
}

enumeration! {
    pub enum ClockPhase: u8 {
        First = 0,
        Second = 1,
    }
}

enumeration! {
    pub enum ClockPolarity: u8 {
        StartsLow = 0,
        StartsHigh = 1,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AsynchronousLine {
    pub format: CharacterFormat,
    pub settings: LineSettings,
}

bits! {
    pub struct CharacterFormat: u16 {
        flow_control: FlowControl = 0..=1,
        stop_bits: StopBits = 2..=3,
        data_bits: DataBits = 4..=6,
        is_big_endian: bool = 7,
    }
}

record! {
    pub struct LineSettings {
        baud: u32,
        receive_queue: u16,
        transmit_queue: u16,
        parity: Parity,
        signals: LineSignals,
    }
}

enumeration! {
    pub enum FlowControl: u8 {
        Disabled = 0,
        Hardware = 1,
        Software = 2,
    }
}

enumeration! {
    pub enum StopBits: u8 {
        Zero = 0,
        One = 1,
        OneAndHalf = 2,
        Two = 3,
    }
}

enumeration! {
    pub enum DataBits: u8 {
        Five = 0,
        Six = 1,
        Seven = 2,
        Eight = 3,
        Nine = 4,
    }
}

enumeration! {
    pub enum Parity: u8 {
        Absent = 0,
        Even = 1,
        Odd = 2,
        Mark = 3,
        Space = 4,
    }
}

bits! {
    pub struct LineSignals: u8 {
        carrier_detect: bool = 2,
        ring_indicator: bool = 3,
        data_set_ready: bool = 4,
        data_terminal_ready: bool = 5,
        clear_to_send: bool = 6,
        request_to_send: bool = 7,
    }
}

bits! {
    pub struct CameraInterface: u16 {
        physical_layer: PhysicalLayer = 0..=1,
        port: u8 = 2..=7,
    }
}

enumeration! {
    pub enum PhysicalLayer: u8 {
        ThreeWirePhases = 0,
        DifferentialPairs = 1,
    }
}

impl SerialProtocol {
    fn decode(kind: u8, flags: u16, reader: &mut Reader<'_>) -> Result<Self> {
        Ok(match kind {
            INTER_INTEGRATED_CIRCUIT => Self::InterIntegratedCircuit(InterIntegratedCircuit {
                addressing: Addressing::from_bits(flags),
                target: reader.read()?,
            }),
            PERIPHERAL_INTERFACE => Self::PeripheralInterface(PeripheralInterface {
                wiring: Wiring::from_bits(flags),
                timing: reader.read()?,
            }),
            ASYNCHRONOUS_LINE => Self::AsynchronousLine(AsynchronousLine {
                format: CharacterFormat::from_bits(flags),
                settings: reader.read()?,
            }),
            CAMERA_INTERFACE => Self::CameraInterface(CameraInterface::from_bits(flags)),
            _ => Self::Unknown { kind, flags },
        })
    }

    fn identity(self) -> Result<(u8, u16)> {
        Ok(match self {
            Self::InterIntegratedCircuit(bus) => {
                (INTER_INTEGRATED_CIRCUIT, bus.addressing.to_bits()?)
            }
            Self::PeripheralInterface(bus) => (PERIPHERAL_INTERFACE, bus.wiring.to_bits()?),
            Self::AsynchronousLine(line) => (ASYNCHRONOUS_LINE, line.format.to_bits()?),
            Self::CameraInterface(link) => (CAMERA_INTERFACE, link.to_bits()?),
            Self::Unknown { kind, flags } => (kind, flags),
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::InterIntegratedCircuit(bus) => writer.write(&bus.target),
            Self::PeripheralInterface(bus) => writer.write(&bus.timing),
            Self::AsynchronousLine(line) => writer.write(&line.settings),
            Self::CameraInterface(_) | Self::Unknown { .. } => Ok(()),
        }
    }
}

record! {
    struct SerialHeader {
        revision: u8,
        source: u8,
        kind: u8,
        flags: SerialFlags,
        protocol_flags: u16,
        protocol_revision: u8,
        length: u16,
    }
}

impl<'data> Layout<'data> for SerialBus<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let mut ahead = reader.clone();
        let header: SerialHeader = ahead.read()?;
        let mut data = ahead.split(header.length.into())?;
        let bus = Self {
            revision: header.revision,
            flags: header.flags,
            protocol: SerialProtocol::decode(header.kind, header.protocol_flags, &mut data)?,
            protocol_revision: header.protocol_revision,
            vendor: data.rest(),
            source: Source {
                index: header.source,
                path: ahead.read()?,
            },
        };
        *reader = ahead;
        Ok(bus)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        let (kind, protocol_flags) = self.protocol.identity()?;
        let mut data = Writer::measuring();
        self.protocol.encode(&mut data)?;
        data.append(self.vendor)?;
        writer.write(&SerialHeader {
            revision: self.revision,
            source: self.source.index,
            kind,
            flags: self.flags,
            protocol_flags,
            protocol_revision: self.protocol_revision,
            length: data.position().try_into()?,
        })?;
        self.protocol.encode(writer)?;
        writer.append(self.vendor)?;
        writer.write(&self.source.path)
    }
}
