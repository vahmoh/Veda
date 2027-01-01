// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Address ranges of any width: the memory, ports and bus numbers of devices and bridges.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;
use crate::resource::source::Source;

const MEMORY: u8 = 0x00;
const PORTS: u8 = 0x01;
const BUS_NUMBERS: u8 = 0x02;
const COMMUNICATION_CHANNELS: u8 = 0x0A;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RangeForm {
    Word,
    DoubleWord,
    #[default]
    QuadWord,
    Extended {
        revision: u8,
        attributes: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeKind {
    Memory(MemoryAttributes),
    Ports(PortAttributes),
    BusNumbers,
    CommunicationChannels,
    Unknown { kind: u8, attributes: u8 },
}

impl Default for RangeKind {
    fn default() -> Self {
        Self::Memory(MemoryAttributes::default())
    }
}

bits! {
    pub struct MemoryAttributes: u8 {
        is_writable: bool = 0,
        caching: Caching = 1..=2,
        usage: MemoryUsage = 3..=4,
        is_translated_to_ports: bool = 5,
    }
}

enumeration! {
    pub enum Caching: u8 {
        Uncacheable = 0,
        Cacheable = 1,
        WriteCombining = 2,
        Prefetchable = 3,
    }
}

enumeration! {
    pub enum MemoryUsage: u8 {
        General = 0,
        Reserved = 1,
        DescriptionTables = 2,
        NonVolatileStorage = 3,
    }
}

bits! {
    pub struct PortAttributes: u8 {
        coverage: PortCoverage = 0..=1,
        is_translated_to_memory: bool = 4,
        is_sparse: bool = 5,
    }
}

enumeration! {
    pub enum PortCoverage: u8 {
        NonLegacyPorts = 1,
        LegacyPorts = 2,
        AllPorts = 3,
    }
}

bits! {
    struct GeneralFlags: u8 {
        is_consumer: bool = 0,
        is_subtractive: bool = 1,
        is_minimum_fixed: bool = 2,
        is_maximum_fixed: bool = 3,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AddressRange<'data> {
    pub form: RangeForm,
    pub kind: RangeKind,
    pub is_consumer: bool,
    pub is_subtractive: bool,
    pub is_minimum_fixed: bool,
    pub is_maximum_fixed: bool,
    pub granularity: u64,
    pub minimum: u64,
    pub maximum: u64,
    pub translation: u64,
    pub length: u64,
    pub source: Option<Source<'data>>,
}

impl<'data> AddressRange<'data> {
    #[must_use]
    pub const fn is_consistent(&self) -> bool {
        let mask = self.granularity;
        let is_vacant = self.minimum | self.maximum | self.length | mask == 0;
        let is_ordered = self.minimum <= self.maximum && mask & mask.wrapping_add(1) == 0;
        let span = self.maximum.wrapping_sub(self.minimum);
        let fixed = (self.is_minimum_fixed, self.is_maximum_fixed);
        let is_legal = match (self.length.checked_sub(1), fixed) {
            (None, (false, false)) => true,
            (None, (true, false)) => self.minimum & mask == 0,
            (None, (false, true)) => self.maximum.wrapping_add(1) & mask == 0,
            (Some(last), (false, false)) => last <= span && self.length & mask == 0,
            (Some(last), (true, true)) => last == span && mask == 0,
            _ => false,
        };
        is_vacant || (is_ordered && is_legal)
    }

    #[must_use]
    pub const fn admits(&self, start: u64, length: u64) -> bool {
        let Some(last) = length.checked_sub(1) else {
            return false;
        };
        let Some(end) = start.checked_add(last) else {
            return false;
        };
        let is_start = if self.is_minimum_fixed {
            start == self.minimum
        } else {
            start >= self.minimum && start & self.granularity == 0
        };
        let is_end = if self.is_maximum_fixed {
            end == self.maximum
        } else {
            end <= self.maximum && end.wrapping_add(1) & self.granularity == 0
        };
        is_start && is_end && (self.length == 0 || self.length == length)
    }

    pub(crate) fn decode(mut form: RangeForm, reader: &mut Reader<'data>) -> Result<Self> {
        let kind = reader.read()?;
        let flags: GeneralFlags = reader.read()?;
        let attributes: u8 = reader.read()?;
        if let RangeForm::Extended { revision, .. } = &mut form {
            [*revision, _] = reader.array()?;
        }
        let mut range = Self {
            form,
            kind: match kind {
                MEMORY => RangeKind::Memory(MemoryAttributes::from_bits(attributes)),
                PORTS => RangeKind::Ports(PortAttributes::from_bits(attributes)),
                BUS_NUMBERS => RangeKind::BusNumbers,
                COMMUNICATION_CHANNELS => RangeKind::CommunicationChannels,
                _ => RangeKind::Unknown { kind, attributes },
            },
            is_consumer: flags.is_consumer,
            is_subtractive: flags.is_subtractive,
            is_minimum_fixed: flags.is_minimum_fixed,
            is_maximum_fixed: flags.is_maximum_fixed,
            granularity: form.read(reader)?,
            minimum: form.read(reader)?,
            maximum: form.read(reader)?,
            translation: form.read(reader)?,
            length: form.read(reader)?,
            source: None,
        };
        if let RangeForm::Extended { attributes, .. } = &mut range.form {
            *attributes = reader.read()?;
        } else {
            range.source = reader.read()?;
        }
        Ok(range)
    }

    pub(crate) fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        let (kind, attributes) = match self.kind {
            RangeKind::Memory(attributes) => (MEMORY, attributes.to_bits()?),
            RangeKind::Ports(attributes) => (PORTS, attributes.to_bits()?),
            RangeKind::BusNumbers => (BUS_NUMBERS, 0),
            RangeKind::CommunicationChannels => (COMMUNICATION_CHANNELS, 0),
            RangeKind::Unknown { kind, attributes } => (kind, attributes),
        };
        let flags = GeneralFlags {
            is_consumer: self.is_consumer,
            is_subtractive: self.is_subtractive,
            is_minimum_fixed: self.is_minimum_fixed,
            is_maximum_fixed: self.is_maximum_fixed,
        };
        writer.append(&[kind, flags.to_bits()?, attributes])?;
        if let RangeForm::Extended { revision, .. } = self.form {
            writer.append(&[revision, 0])?;
        }
        self.form.write(self.granularity, writer)?;
        self.form.write(self.minimum, writer)?;
        self.form.write(self.maximum, writer)?;
        self.form.write(self.translation, writer)?;
        self.form.write(self.length, writer)?;
        match self.form {
            RangeForm::Extended { attributes, .. } if self.source.is_none() => {
                writer.write(&attributes)
            }
            RangeForm::Extended { .. } => Err(Error::ValueOutOfRange),
            _ => writer.write(&self.source),
        }
    }
}

impl RangeForm {
    fn read(self, reader: &mut Reader<'_>) -> Result<u64> {
        match self {
            Self::Word => reader.read::<u16>().map(u64::from),
            Self::DoubleWord => reader.read::<u32>().map(u64::from),
            Self::QuadWord | Self::Extended { .. } => reader.read(),
        }
    }

    fn write(self, value: u64, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::Word => write_narrow::<u16>(value, writer),
            Self::DoubleWord => write_narrow::<u32>(value, writer),
            Self::QuadWord | Self::Extended { .. } => writer.write(&value),
        }
    }
}

fn write_narrow<Integer: TryFrom<u64> + for<'any> Layout<'any>>(
    value: u64,
    writer: &mut Writer<'_>,
) -> Result<()> {
    writer.write(&Integer::try_from(value).map_err(|_| Error::ValueOutOfRange)?)
}
