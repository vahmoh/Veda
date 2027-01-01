// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The sixteen byte cell in which the machine keeps every object, reference and control record.

use crate::bytecode::operation::{Operation, Signature};
use crate::foundation::error::Result;
use crate::foundation::layout::Layout;
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;

pub(crate) type Cell = [u8; 16];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Block(pub(crate) u32);

impl Block {
    pub(crate) const NONE: Self = Self(0);

    pub(crate) const fn present(self) -> Option<Self> {
        if self.0 == 0 { None } else { Some(self) }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Slot(pub(crate) u32);

impl Slot {
    pub(crate) const NONE: Self = Self(0);
    pub(crate) const ROOT: Self = Self(4);

    pub(crate) const fn present(self) -> Option<Self> {
        if self.0 == 0 { None } else { Some(self) }
    }
}

const INTEGER: u8 = 0x01;

macro_rules! values {
    ($(
        $tag:tt => $variant:ident
            $({ $($field:ident: $kind:ident @ $place:ident),* $(,)? })?,
    )*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Value {
            $($variant $({ $($field: $kind),* })?,)*
        }

        impl Value {
            #[inline]
            pub(crate) fn pack(self) -> Cell {
                if let Self::Integer { value } = self {
                    return Parts {
                        tag: INTEGER,
                        long: value,
                        ..Parts::default()
                    }
                    .join();
                }
                self.pack_rarely()
            }

            fn pack_rarely(self) -> Cell {
                let mut parts = Parts::default();
                match self {
                    $(Self::$variant $({ $($field),* })? => {
                        parts.tag = $tag;
                        $($(parts.$place = $field.into();)*)?
                    })*
                }
                parts.join()
            }

            #[inline]
            pub(crate) fn unpack(cell: &Cell) -> Self {
                let parts = Parts::split(cell);
                if parts.tag == INTEGER {
                    return Self::Integer { value: parts.long };
                }
                Self::unpack_rarely(cell)
            }

            fn unpack_rarely(cell: &Cell) -> Self {
                let parts = Parts::split(cell);
                match parts.tag {
                    $($tag => Self::$variant $({ $($field: parts.$place.into()),* })?,)*
                    _ => Self::Uninitialized,
                }
            }
        }
    };
}

impl Value {
    pub(crate) const fn number(self) -> u64 {
        if let Self::Integer { value } = self {
            value
        } else {
            0
        }
    }

    pub(crate) const fn slot(self) -> Slot {
        if let Self::Alias { slot } | Self::NodeReference { slot } = self {
            slot
        } else {
            Slot::NONE
        }
    }

    #[inline]
    pub(crate) const fn is_reference(self) -> bool {
        matches!(
            self,
            Self::NodeReference { .. }
                | Self::LocalReference { .. }
                | Self::ElementReference { .. }
                | Self::ByteReference { .. }
        )
    }

    #[inline]
    pub(crate) const fn is_place(self) -> bool {
        self.is_reference() || matches!(self, Self::Debug)
    }
}

values! {
    0x00 => Uninitialized,
    INTEGER => Integer { value: u64 @ long },
    0x02 => String { block: Block @ word },
    0x03 => Buffer { block: Block @ word },
    0x04 => Package { block: Block @ word },
    0x05 => FieldUnit { group: Block @ word, offset: u32 @ low, length: u32 @ high },
    0x06 => Device,
    0x07 => Event { block: Block @ word },
    0x08 => Method {
        flags: u8 @ byte,
        depth: u16 @ half,
        owner: u32 @ word,
        start: u32 @ low,
        end: u32 @ high,
    },
    0x09 => Mutex { block: Block @ word },
    0x0A => Region { block: Block @ word },
    0x0B => PowerResource { level: u8 @ byte, order: u16 @ half },
    0x0C => Processor { identifier: u8 @ byte, length: u16 @ half, address: u32 @ word },
    0x0D => ThermalZone,
    0x0E => BufferField {
        is_slice: bool @ flag,
        block: Block @ word,
        offset: u32 @ low,
        length: u32 @ high,
    },
    0x0F => Definition { block: Block @ word },
    0x10 => Debug,
    0x11 => Alias { slot: Slot @ word },
    0x12 => InterfaceQuery,
    0x20 => NodeReference { slot: Slot @ word },
    0x21 => LocalReference { block: Block @ word },
    0x22 => ElementReference { block: Block @ word, index: u32 @ low },
    0x23 => ByteReference { block: Block @ word, index: u32 @ low },
    0x24 => UnresolvedName { slot: Slot @ word, position: u32 @ low },
    0x25 => Boxed { block: Block @ word },
    0x30 => Local { index: u8 @ byte },
    0x31 => Argument { index: u8 @ byte },
    0x32 => Nothing,
    0x33 => Position { position: u32 @ word },
    0x34 => Context { level: u8 @ byte, slot: Slot @ word, frame: u32 @ low, position: u32 @ high },
    0x35 => Owner { first: Slot @ word, since: u32 @ low },
    0x36 => Lock { level: u8 @ byte, depth: u16 @ half, owner: u32 @ word, next: Block @ low },
    0x37 => Connection { space: u8 @ byte, scope: u64 @ long },
}

#[derive(Clone, Copy, Debug, Default)]
struct Parts {
    tag: u8,
    flag: bool,
    byte: u8,
    half: u16,
    word: u32,
    low: u32,
    high: u32,
    long: u64,
}

impl Parts {
    #[inline]
    fn join(self) -> Cell {
        let long = self.long | u64::from(self.low) | u64::from(self.high).wrapping_shl(32);
        let short = u64::from(self.tag)
            | u64::from(self.byte | u8::from(self.flag)).wrapping_shl(8)
            | u64::from(self.half).wrapping_shl(16)
            | u64::from(self.word).wrapping_shl(32);
        (u128::from(short) | u128::from(long).wrapping_shl(64)).to_le_bytes()
    }

    #[inline]
    const fn split(cell: &Cell) -> Self {
        let [
            tag,
            byte,
            half_low,
            half_high,
            word @ ..,
            _,
            _,
            _,
            _,
            _,
            _,
            _,
            _,
        ] = *cell;
        let [_, _, _, _, _, _, _, _, long @ ..] = *cell;
        let [low @ .., _, _, _, _] = long;
        let [_, _, _, _, high @ ..] = long;
        Self {
            tag,
            flag: byte != 0,
            byte,
            half: u16::from_le_bytes([half_low, half_high]),
            word: u32::from_le_bytes(word),
            low: u32::from_le_bytes(low),
            high: u32::from_le_bytes(high),
            long: u64::from_le_bytes(long),
        }
    }
}

macro_rules! handles {
    ($($handle:ident)*) => {
        $(
            impl From<$handle> for u32 {
                fn from(handle: $handle) -> Self {
                    handle.0
                }
            }

            impl From<u32> for $handle {
                fn from(index: u32) -> Self {
                    Self(index)
                }
            }

            impl Layout<'_> for $handle {
                fn decode(reader: &mut Reader<'_>) -> Result<Self> {
                    reader.read().map(Self)
                }

                fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
                    writer.write(&self.0)
                }
            }
        )*
    };
}

handles!(Block Slot);

macro_rules! activities {
    ($($(#[$attribute:meta])? $number:literal => $activity:ident,)*) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub(crate) enum Activity {
            Operation(Operation),
            $($(#[$attribute])? $activity,)*
        }

        impl Activity {
            #[inline]
            const fn number(self) -> u8 {
                match self {
                    Self::Operation(operation) => operation.number(),
                    $(Self::$activity => $number,)*
                }
            }

            #[inline]
            fn from_number(number: u8) -> Self {
                match number {
                    $($number => Self::$activity,)*
                    _ => Operation::from_number(number).map_or_else(Self::default, Self::Operation),
                }
            }
        }
    };
}

activities! {
    #[default]
    0x80 => Completion,
    0x81 => Invocation,
    0x82 => Definition,
    0x83 => Transfer,
    0x84 => Location,
    0x85 => Commitment,
    0x86 => Initialization,
    0x87 => Announcement,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Record {
    pub(crate) activity: Activity,
    pub(crate) distance: u8,
    pub(crate) stage: u8,
    pub(crate) signature: Signature,
    pub(crate) limit: u32,
    pub(crate) start: u32,
}

impl Record {
    const TAG: u8 = 0xF0;
    const STAGE_SHIFT: u32 = 28;

    pub(crate) fn pack(self) -> Cell {
        Parts {
            tag: Self::TAG,
            flag: false,
            byte: self.distance,
            half: self.activity.number().into(),
            word: self.limit,
            low: self.signature.bits() | u32::from(self.stage).wrapping_shl(Self::STAGE_SHIFT),
            high: self.start,
            long: 0,
        }
        .join()
    }

    pub(crate) fn unpack(cell: &Cell) -> Self {
        let parts = Parts::split(cell);
        let [stage, ..] = parts.low.wrapping_shr(Self::STAGE_SHIFT).to_le_bytes();
        Self {
            activity: Activity::from_number(parts.half.to_le_bytes()[0]),
            distance: parts.byte,
            stage,
            signature: Signature::from_bits(parts.low & u32::MAX.wrapping_shr(4)),
            limit: parts.word,
            start: parts.high,
        }
    }
}
