// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The alert standard format table (ASF!), which lets a network card watch the system.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{Layout, patch};
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::foundation::writer::Writer;
use crate::table::system::header::Description;

const LAST_FLAG: u8 = 0x80;
const LARGEST_KIND: u64 = 0x7F;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AlertStandard<'data> {
    pub structures: List<'data, AlertStructure<'data>>,
}

impl<'data> Layout<'data> for AlertStandard<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let mut ahead = reader.clone();
        let mut count = 0_usize;
        while let Some(kind) = ahead.remaining().first() {
            count = count.saturating_add(1);
            if kind & LAST_FLAG != 0 || AlertFrame::open(&mut ahead).is_err() {
                break;
            }
        }
        let structures = List::counted(reader, count);
        reader.rest();
        Ok(Self { structures })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        let mut last = None;
        for structure in self.structures {
            last = Some(writer.position());
            writer.write(&structure?)?;
        }
        last.map_or(Ok(()), |position| {
            let kind = writer.written().get(position).copied();
            patch(writer, position, &(kind.unwrap_or_default() | LAST_FLAG))
        })
    }
}

impl<'data> Description<'data> for AlertStandard<'data> {
    const SIGNATURE: [u8; 4] = *b"ASF!";
    const REVISION: u8 = 0x20;
}

tagged! {
    pub enum AlertStructure<'data> in AlertFrame {
        Information(AlertInformation) = 0,
        Sensors(AlertSensors<'data>) = 1,
        Controls(AlertControls<'data>) = 2,
        Boot(AlertBoot) = 3,
        Addresses(AlertAddresses<'data>) = 4,
    }
}

struct AlertFrame;

impl AlertFrame {
    fn open<'data>(reader: &mut Reader<'data>) -> Result<(u64, Reader<'data>)> {
        let (kind, content) = Frame::<u8, 1, u16>::open(reader)?;
        Ok((kind & LARGEST_KIND, content))
    }

    fn close(writer: &mut Writer<'_>, start: usize, kind: u64) -> Result<()> {
        if kind > LARGEST_KIND {
            return Err(Error::ValueOutOfRange);
        }
        Frame::<u8, 1, u16>::close(writer, start, kind)
    }
}

record! {
    pub struct AlertInformation {
        _: 4,
        minimum_watchdog_seconds: u8,
        minimum_polling_interval: u8,
        system: u16,
        manufacturer: u32,
        flags: AlertInformationFlags,
        _: 3,
    }
}

bits! {
    pub struct AlertInformationFlags: u8 {
        uses_checked_bus_protocols: bool = 0,
    }
}

record! {
    pub struct AlertSensors<'data> {
        _: 4,
        assertion_mask: u8,
        deassertion_mask: u8,
        let count: u8 = alerts,
        _: u8 = 12,
        alerts: List<'data, AlertSensor>[count],
    }
}

record! {
    pub struct AlertSensor {
        address: u8,
        command: u8,
        mask: u8,
        value: u8,
        sensor_kind: u8,
        event_kind: u8,
        event_offset: u8,
        event_source: u8,
        severity: u8,
        sensor: u8,
        entity: u8,
        instance: u8,
    }
}

record! {
    pub struct AlertControls<'data> {
        _: 4,
        let count: u8 = controls,
        _: u8 = 4,
        _: 2,
        controls: List<'data, AlertControl>[count],
    }
}

record! {
    pub struct AlertControl {
        function: AlertControlFunction,
        address: u8,
        command: u8,
        value: u8,
    }
}

enumeration! {
    pub enum AlertControlFunction: u8 {
        Reset = 0,
        PowerOff = 1,
        PowerOn = 2,
        PowerCycle = 3,
    }
}

record! {
    pub struct AlertBoot {
        _: 4,
        capabilities: [u8; 7],
        completion: u8,
        enterprise: u32,
        command: u8,
        parameter: u16,
        options: u16,
        manufacturer_options: u16,
    }
}

record! {
    pub struct AlertAddresses<'data> {
        _: 4,
        memory_address: u8,
        let count: u8 = devices,
        devices: &'data [u8][count],
    }
}
