// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// General purpose pins: connections, functions and configurations of pins and groups.

use crate::foundation::bits::{bits, enumeration, extract, insert};
use crate::foundation::error::Result;
use crate::foundation::layout::{Layout, length};
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::text::Text;
use crate::foundation::writer::Writer;
use crate::resource::interrupt::{Placement, Signaling};
use crate::resource::source::Source;

const REVISION: u8 = 1;
const HEADER: usize = 3;
const INTERRUPT: u8 = 0;
const INPUT_OUTPUT: u8 = 1;
const RESTRICTION: [u32; 2] = [0, 1];
const SHARING: u32 = 3;

const CONNECTED: Placement = Placement {
    trigger: 0,
    polarity: [1, 2],
    sharing: SHARING,
    wake: 4,
};

#[derive(Clone, Copy, Debug)]
struct Parts {
    pins: bool,
    source: bool,
    label: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Attachments<'data> {
    pins: List<'data, u16>,
    source: Source<'data>,
    label: Text<'data>,
    vendor: &'data [u8],
}

impl<'data> Attachments<'data> {
    fn decode(parts: Parts, content: &Reader<'data>, reader: &mut Reader<'data>) -> Result<Self> {
        let pins = read_part(parts.pins, reader)?;
        let index = read_part(parts.source, reader)?;
        let path = read_part(parts.source, reader)?;
        let label = read_part(parts.label, reader)?;
        let vendor = reader.read()?;
        let vendor_length = usize::from(reader.read::<u16>()?);
        reader.rest();
        Ok(Self {
            pins: List::from_reader(&section(content, pins, &[path, label, vendor])?),
            source: Source {
                index,
                path: section(content, path, &[label, vendor])?.read()?,
            },
            label: section(content, label, &[vendor])?.read()?,
            vendor: if vendor_length == 0 {
                &[]
            } else {
                section(content, vendor, &[])?.take(vendor_length)?
            },
        })
    }

    fn encode(&self, parts: Parts, start: usize, writer: &mut Writer<'_>) -> Result<()> {
        let mut table = size_of::<[u16; 2]>();
        for (is_present, size) in [(parts.pins, 2), (parts.source, 3), (parts.label, 2)] {
            table = table.saturating_add(if is_present { size } else { 0 });
        }
        let head = writer.position().saturating_sub(start);
        let mut end = HEADER.saturating_add(head).saturating_add(table);
        let mut place = |length: usize| {
            let offset = u16::try_from(end);
            end = end.saturating_add(length);
            offset
        };
        let pins = place(length(&self.pins)?)?;
        let terminated = |text: Text<'_>| text.length().saturating_add(1);
        let path = place(self.source.path.map_or(0, terminated))?;
        let label = place(if parts.label {
            terminated(self.label)
        } else {
            0
        })?;
        let vendor = place(self.vendor.len())?;
        if parts.pins {
            writer.write(&pins)?;
        }
        if parts.source {
            writer.write(&self.source.index)?;
            writer.write(&if self.source.path.is_some() { path } else { 0 })?;
        }
        if parts.label {
            writer.write(&label)?;
        }
        writer.write(&vendor)?;
        writer.write(&u16::try_from(self.vendor.len())?)?;
        writer.write(&self.pins)?;
        writer.write(&self.source.path)?;
        if parts.label {
            writer.write(&self.label)?;
        }
        writer.append(self.vendor)
    }
}

fn read_part<'data, Value: Layout<'data> + Default>(
    is_present: bool,
    reader: &mut Reader<'data>,
) -> Result<Value> {
    if is_present {
        reader.read()
    } else {
        Ok(Value::default())
    }
}

fn section<'data>(content: &Reader<'data>, start: u16, followers: &[u16]) -> Result<Reader<'data>> {
    if start == 0 {
        return Ok(Reader::new(&[]));
    }
    let end = followers
        .iter()
        .filter(|follower| **follower >= start)
        .min();
    let length = end.map_or(usize::MAX, |end| end.abs_diff(start).into());
    let mut section = content.clone();
    let start = usize::from(start).checked_sub(HEADER);
    section.skip(start.ok_or_else(|| content.invalid_structure())?)?;
    section.split(length.min(section.remaining().len()))
}

macro_rules! descriptors {
    ($(pub struct $name:ident { $($body:tt)* } with $($part:ident)*;)*) => {
        $(descriptors!(@attach $name { $($body)* } [] [] $($part)*);)*
    };
    (@attach $name:ident $body:tt [$($field:tt)*] [$($part:ident)*] pins $($rest:ident)*) => {
        descriptors!(
            @attach $name $body
            [$($field)* (pins: List<'data, u16>)] [$($part)* pins] $($rest)*
        );
    };
    (@attach $name:ident $body:tt [$($field:tt)*] [$($part:ident)*] source $($rest:ident)*) => {
        descriptors!(
            @attach $name $body
            [$($field)* (source: Source<'data>)] [$($part)* source] $($rest)*
        );
    };
    (@attach $name:ident $body:tt [$($field:tt)*] [$($part:ident)*] label $($rest:ident)*) => {
        descriptors!(
            @attach $name $body
            [$($field)* (label: Text<'data>)] [$($part)* label] $($rest)*
        );
    };
    (
        @attach $name:ident { $($field:ident: $kind:ty,)* }
        [$(($attachment:ident: $attached:ty))*] [$($part:ident)*]
    ) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name<'data> {
            pub revision: u8,
            $(pub $field: $kind,)*
            $(pub $attachment: $attached,)*
            pub vendor: &'data [u8],
        }

        impl Default for $name<'_> {
            fn default() -> Self {
                Self {
                    revision: REVISION,
                    $($field: Default::default(),)*
                    $($attachment: Default::default(),)*
                    vendor: &[],
                }
            }
        }

        impl $name<'_> {
            const PARTS: Parts = Parts {
                $($part: true,)*
                ..Parts { pins: false, source: false, label: false }
            };
        }

        impl<'data> Layout<'data> for $name<'data> {
            fn decode(reader: &mut Reader<'data>) -> Result<Self> {
                let content = reader.clone();
                let mut ahead = reader.clone();
                let revision = ahead.read()?;
                $(let $field = ahead.read()?;)*
                let attachments = Attachments::decode(Self::PARTS, &content, &mut ahead)?;
                *reader = ahead;
                Ok(Self {
                    revision,
                    $($field,)*
                    $($attachment: attachments.$attachment,)*
                    vendor: attachments.vendor,
                })
            }

            fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
                let start = writer.position();
                writer.write(&self.revision)?;
                $(writer.write(&self.$field)?;)*
                let attachments = Attachments {
                    $($attachment: self.$attachment,)*
                    vendor: self.vendor,
                    ..Attachments::default()
                };
                attachments.encode(Self::PARTS, start, writer)
            }
        }
    };
}

descriptors! {
    pub struct PinConnection {
        usage: PinUsage,
        pull: PinPull,
        drive_strength: u16,
        debounce_timeout: u16,
    } with pins source;

    pub struct PinFunction {
        sharing: PinSharing,
        pull: PinPull,
        function: u16,
    } with pins source;

    pub struct PinConfiguration {
        flags: PinFlags,
        setting: PinSetting,
        value: u32,
    } with pins source;

    pub struct PinGroup {
        role: PinRole,
    } with pins label;

    pub struct PinGroupFunction {
        flags: PinFlags,
        function: u16,
    } with source label;

    pub struct PinGroupConfiguration {
        flags: PinFlags,
        setting: PinSetting,
        value: u32,
    } with source label;
}

impl PinConnection<'_> {
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        let mut pins = self.pins.iter();
        let is_interrupt = matches!(self.usage.mode, PinMode::Interrupt(_));
        pins.next().is_some() && (!is_interrupt || pins.next().is_none())
    }
}

bits! {
    pub struct PinSharing: u16 {
        is_shared: bool = 0,
    }
}

bits! {
    pub struct PinRole: u16 {
        is_consumer: bool = 0,
    }
}

bits! {
    pub struct PinFlags: u16 {
        is_shared: bool = 0,
        is_consumer: bool = 1,
    }
}

enumeration! {
    pub enum PinPull: u8 {
        Default = 0,
        Up = 1,
        Down = 2,
        Disabled = 3,
    }
}

enumeration! {
    pub enum PinSetting: u8 {
        Default = 0x00,
        BiasPullUp = 0x01,
        BiasPullDown = 0x02,
        BiasDefault = 0x03,
        BiasDisable = 0x04,
        BiasHighImpedance = 0x05,
        BiasBusHold = 0x06,
        DriveOpenDrain = 0x07,
        DriveOpenSource = 0x08,
        DrivePushPull = 0x09,
        DriveStrength = 0x0A,
        SlewRate = 0x0B,
        InputDebounce = 0x0C,
        InputSchmittTrigger = 0x0D,
    }
}

enumeration! {
    pub enum PinRestriction: u8 {
        Unrestricted = 0,
        InputOnly = 1,
        OutputOnly = 2,
        Preserved = 3,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinMode {
    Interrupt(Signaling),
    InputOutput {
        restriction: PinRestriction,
        is_shared: bool,
    },
    Unknown {
        kind: u8,
        flags: u16,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinUsage {
    pub mode: PinMode,
    pub is_consumer: bool,
}

impl Default for PinUsage {
    fn default() -> Self {
        Self {
            mode: PinMode::Interrupt(Signaling::default()),
            is_consumer: false,
        }
    }
}

impl Layout<'_> for PinUsage {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let mut ahead = reader.clone();
        let kind = ahead.read()?;
        let role: PinRole = ahead.read()?;
        let flags: u16 = ahead.read()?;
        *reader = ahead;
        let [low, high] = RESTRICTION;
        Ok(Self {
            mode: match kind {
                INTERRUPT => PinMode::Interrupt(Signaling::unpack(flags.into(), CONNECTED)),
                INPUT_OUTPUT => PinMode::InputOutput {
                    restriction: extract(flags.into(), low, high),
                    is_shared: extract(flags.into(), SHARING, SHARING),
                },
                _ => PinMode::Unknown { kind, flags },
            },
            is_consumer: role.is_consumer,
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        let is_consumer = self.is_consumer;
        let [low, high] = RESTRICTION;
        let (kind, flags) = match self.mode {
            PinMode::Interrupt(signaling) => (INTERRUPT, signaling.pack(CONNECTED)?),
            PinMode::InputOutput {
                restriction,
                is_shared,
            } => {
                let sharing = insert(is_shared, SHARING, SHARING)?;
                (INPUT_OUTPUT, insert(restriction, low, high)? | sharing)
            }
            PinMode::Unknown { kind, flags } => (kind, flags.into()),
        };
        writer.write(&kind)?;
        writer.write(&PinRole { is_consumer })?;
        writer.write(&u16::try_from(flags)?)
    }
}
