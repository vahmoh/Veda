// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Every resource descriptor the specification defines, behind the tag that announces it.

use crate::foundation::address::{AccessSize, AddressSpace, GenericAddress};
use crate::foundation::bits::enumeration;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{Layout, patch};
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;
use crate::resource::address::{AddressRange, RangeForm};
use crate::resource::channel::{Channels, FixedChannel};
use crate::resource::clock::ClockInput;
use crate::resource::interrupt::{ExtendedInterrupts, Interrupts};
use crate::resource::pin::{
    PinConfiguration, PinConnection, PinFunction, PinGroup, PinGroupConfiguration, PinGroupFunction,
};
use crate::resource::range::{MemoryForm, MemoryRange, PortForm, PortRange};
use crate::resource::serial::SerialBus;

const LARGE: u8 = 0x80;
const SMALL_LENGTH: u8 = 0x07;
const SMALL_SHIFT: u32 = 3;

const INTERRUPTS: u8 = 0x04;
const CHANNELS: u8 = 0x05;
const START_DEPENDENT: u8 = 0x06;
const END_DEPENDENT: u8 = 0x07;
const PORTS: u8 = 0x08;
const FIXED_PORTS: u8 = 0x09;
const FIXED_CHANNEL: u8 = 0x0A;
const SMALL_VENDOR: u8 = 0x0E;
pub(crate) const END: u8 = 0x0F;
const MEMORY_24: u8 = 0x81;
const REGISTER: u8 = 0x82;
const VENDOR: u8 = 0x84;
const MEMORY_32: u8 = 0x85;
const FIXED_MEMORY: u8 = 0x86;
const DOUBLE_WORD_ADDRESSES: u8 = 0x87;
const WORD_ADDRESSES: u8 = 0x88;
const EXTENDED_INTERRUPTS: u8 = 0x89;
const QUAD_WORD_ADDRESSES: u8 = 0x8A;
const EXTENDED_ADDRESSES: u8 = 0x8B;
const PIN_CONNECTION: u8 = 0x8C;
const PIN_FUNCTION: u8 = 0x8D;
const SERIAL_BUS: u8 = 0x8E;
const PIN_CONFIGURATION: u8 = 0x8F;
const PIN_GROUP: u8 = 0x90;
const PIN_GROUP_FUNCTION: u8 = 0x91;
const PIN_GROUP_CONFIGURATION: u8 = 0x92;
const CLOCK_INPUT: u8 = 0x93;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Descriptor<'data> {
    Interrupts(Interrupts),
    ExtendedInterrupts(ExtendedInterrupts<'data>),
    Channels(Channels),
    FixedChannel(FixedChannel),
    StartDependent(Preference),
    EndDependent,
    Memory(MemoryRange),
    Ports(PortRange),
    Addresses(AddressRange<'data>),
    Register(GenericAddress),
    PinConnection(PinConnection<'data>),
    PinFunction(PinFunction<'data>),
    PinConfiguration(PinConfiguration<'data>),
    PinGroup(PinGroup<'data>),
    PinGroupFunction(PinGroupFunction<'data>),
    PinGroupConfiguration(PinGroupConfiguration<'data>),
    SerialBus(SerialBus<'data>),
    ClockInput(ClockInput<'data>),
    SmallVendor(&'data [u8]),
    Vendor(&'data [u8]),
    Unknown { tag: u8, data: &'data [u8] },
}

enumeration! {
    pub enum Priority: u8 {
        Good = 0,
        Acceptable = 1,
        Poor = 2,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preference {
    pub compatibility: Priority,
    pub performance: Priority,
    pub is_brief: bool,
}

impl Preference {
    const PERFORMANCE_SHIFT: u32 = 2;
    const MASK: u8 = 0x03;

    const BRIEF: Self = Self {
        compatibility: Priority::Acceptable,
        performance: Priority::Acceptable,
        is_brief: true,
    };
}

impl Layout<'_> for Preference {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let flags: Option<u8> = reader.read()?;
        Ok(flags.map_or(Self::BRIEF, |flags| Self {
            compatibility: (flags & Self::MASK).into(),
            performance: (flags.wrapping_shr(Self::PERFORMANCE_SHIFT) & Self::MASK).into(),
            is_brief: false,
        }))
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        if *self == Self::BRIEF {
            return Ok(());
        }
        let compatibility = u8::from(self.compatibility);
        let performance = u8::from(self.performance);
        if self.is_brief || compatibility > Self::MASK || performance > Self::MASK {
            return Err(Error::ValueOutOfRange);
        }
        writer.write(&(performance.wrapping_shl(Self::PERFORMANCE_SHIFT) | compatibility))
    }
}

pub(crate) fn open<'data>(reader: &mut Reader<'data>) -> Result<(u8, Reader<'data>)> {
    let mut ahead = reader.clone();
    let lead: u8 = ahead.read()?;
    let (tag, length) = if lead & LARGE == 0 {
        (lead.wrapping_shr(SMALL_SHIFT), (lead & SMALL_LENGTH).into())
    } else {
        (lead, ahead.read::<u16>()?)
    };
    let content = ahead.split(length.into())?;
    *reader = ahead;
    Ok((tag, content))
}

fn wrap(
    tag: u8,
    writer: &mut Writer<'_>,
    content: impl FnOnce(&mut Writer<'_>) -> Result<()>,
) -> Result<()> {
    let start = writer.position();
    let header = if tag & LARGE == 0 { 1 } else { 3 };
    writer.fill(0, header)?;
    content(writer)?;
    let length = writer
        .position()
        .saturating_sub(start)
        .saturating_sub(header);
    if tag & LARGE == 0 {
        let length = u8::try_from(length)
            .ok()
            .filter(|length| *length <= SMALL_LENGTH && tag <= END)
            .ok_or(Error::ValueOutOfRange)?;
        patch(writer, start, &(tag.wrapping_shl(SMALL_SHIFT) | length))
    } else {
        let length = u16::try_from(length)?;
        patch(writer, start, &tag)?;
        patch(writer, start.saturating_add(1), &length)
    }
}

impl<'data> Layout<'data> for Descriptor<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let (tag, mut content) = open(reader)?;
        let extended = RangeForm::Extended {
            revision: 0,
            attributes: 0,
        };
        let content = &mut content;
        match tag {
            INTERRUPTS => content.read().map(Self::Interrupts),
            CHANNELS => content.read().map(Self::Channels),
            START_DEPENDENT => content.read().map(Self::StartDependent),
            END_DEPENDENT => Ok(Self::EndDependent),
            PORTS => PortRange::decode(PortForm::Relocatable, content).map(Self::Ports),
            FIXED_PORTS => PortRange::decode(PortForm::Fixed, content).map(Self::Ports),
            FIXED_CHANNEL => content.read().map(Self::FixedChannel),
            SMALL_VENDOR => Ok(Self::SmallVendor(content.rest())),
            MEMORY_24 => MemoryRange::decode(MemoryForm::Bits24, content).map(Self::Memory),
            REGISTER => content.read().map(Self::Register),
            VENDOR => Ok(Self::Vendor(content.rest())),
            MEMORY_32 => MemoryRange::decode(MemoryForm::Bits32, content).map(Self::Memory),
            FIXED_MEMORY => MemoryRange::decode(MemoryForm::Fixed, content).map(Self::Memory),
            WORD_ADDRESSES => AddressRange::decode(RangeForm::Word, content).map(Self::Addresses),
            DOUBLE_WORD_ADDRESSES => {
                AddressRange::decode(RangeForm::DoubleWord, content).map(Self::Addresses)
            }
            QUAD_WORD_ADDRESSES => {
                AddressRange::decode(RangeForm::QuadWord, content).map(Self::Addresses)
            }
            EXTENDED_ADDRESSES => AddressRange::decode(extended, content).map(Self::Addresses),
            EXTENDED_INTERRUPTS => content.read().map(Self::ExtendedInterrupts),
            PIN_CONNECTION => content.read().map(Self::PinConnection),
            PIN_FUNCTION => content.read().map(Self::PinFunction),
            SERIAL_BUS => content.read().map(Self::SerialBus),
            PIN_CONFIGURATION => content.read().map(Self::PinConfiguration),
            PIN_GROUP => content.read().map(Self::PinGroup),
            PIN_GROUP_FUNCTION => content.read().map(Self::PinGroupFunction),
            PIN_GROUP_CONFIGURATION => content.read().map(Self::PinGroupConfiguration),
            CLOCK_INPUT => content.read().map(Self::ClockInput),
            _ => Ok(Self::Unknown {
                tag,
                data: content.rest(),
            }),
        }
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        wrap(self.tag(), writer, |writer| match self {
            Self::Interrupts(content) => writer.write(content),
            Self::ExtendedInterrupts(content) => writer.write(content),
            Self::Channels(content) => writer.write(content),
            Self::FixedChannel(content) => writer.write(content),
            Self::StartDependent(content) => writer.write(content),
            Self::EndDependent => Ok(()),
            Self::Memory(content) => content.encode(writer),
            Self::Ports(content) => content.encode(writer),
            Self::Addresses(content) => content.encode(writer),
            Self::Register(content) => writer.write(content),
            Self::PinConnection(content) => writer.write(content),
            Self::PinFunction(content) => writer.write(content),
            Self::PinConfiguration(content) => writer.write(content),
            Self::PinGroup(content) => writer.write(content),
            Self::PinGroupFunction(content) => writer.write(content),
            Self::PinGroupConfiguration(content) => writer.write(content),
            Self::SerialBus(content) => writer.write(content),
            Self::ClockInput(content) => writer.write(content),
            Self::SmallVendor(data) | Self::Vendor(data) | Self::Unknown { data, .. } => {
                writer.append(data)
            }
        })
    }
}

impl Descriptor<'_> {
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        match self {
            Self::ExtendedInterrupts(interrupts) => interrupts.is_consistent(),
            Self::StartDependent(preference) => {
                let priorities = [preference.compatibility, preference.performance];
                !priorities
                    .iter()
                    .any(|priority| matches!(priority, Priority::Unknown(_)))
            }
            Self::Memory(range) => range.is_consistent(),
            Self::Ports(range) => range.is_consistent(),
            Self::Addresses(range) => range.is_consistent(),
            Self::Register(register) => {
                let is_message = register.space == AddressSpace::PlatformCommunicationsChannel;
                is_message || !matches!(register.access, AccessSize::Unknown(_))
            }
            Self::PinConnection(connection) => connection.is_consistent(),
            Self::PinFunction(PinFunction { pins, .. })
            | Self::PinConfiguration(PinConfiguration { pins, .. })
            | Self::PinGroup(PinGroup { pins, .. }) => !pins.is_empty(),
            _ => true,
        }
    }

    const fn tag(&self) -> u8 {
        match self {
            Self::Interrupts(_) => INTERRUPTS,
            Self::ExtendedInterrupts(_) => EXTENDED_INTERRUPTS,
            Self::Channels(_) => CHANNELS,
            Self::FixedChannel(_) => FIXED_CHANNEL,
            Self::StartDependent(_) => START_DEPENDENT,
            Self::EndDependent => END_DEPENDENT,
            Self::Memory(range) => match range.form {
                MemoryForm::Bits24 => MEMORY_24,
                MemoryForm::Bits32 => MEMORY_32,
                MemoryForm::Fixed => FIXED_MEMORY,
            },
            Self::Ports(range) => match range.form {
                PortForm::Relocatable => PORTS,
                PortForm::Fixed => FIXED_PORTS,
            },
            Self::Addresses(range) => match range.form {
                RangeForm::Word => WORD_ADDRESSES,
                RangeForm::DoubleWord => DOUBLE_WORD_ADDRESSES,
                RangeForm::QuadWord => QUAD_WORD_ADDRESSES,
                RangeForm::Extended { .. } => EXTENDED_ADDRESSES,
            },
            Self::Register(_) => REGISTER,
            Self::PinConnection(_) => PIN_CONNECTION,
            Self::PinFunction(_) => PIN_FUNCTION,
            Self::PinConfiguration(_) => PIN_CONFIGURATION,
            Self::PinGroup(_) => PIN_GROUP,
            Self::PinGroupFunction(_) => PIN_GROUP_FUNCTION,
            Self::PinGroupConfiguration(_) => PIN_GROUP_CONFIGURATION,
            Self::SerialBus(_) => SERIAL_BUS,
            Self::ClockInput(_) => CLOCK_INPUT,
            Self::SmallVendor(_) => SMALL_VENDOR,
            Self::Vendor(_) => VENDOR,
            Self::Unknown { tag, .. } => *tag,
        }
    }
}
