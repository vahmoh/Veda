// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Interrupt lines in both their legacy and extended forms, and how they signal.

use crate::foundation::bits::{choice, enumeration, extract, insert};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;
use crate::resource::source::Source;

const LEGACY: Placement = Placement {
    trigger: 0,
    polarity: [3, 3],
    sharing: 4,
    wake: 5,
};

const EXTENDED: Placement = Placement {
    trigger: 1,
    polarity: [2, 2],
    sharing: 3,
    wake: 4,
};

const CONSUMER: u32 = 0;
const MOST_NUMBERS: usize = 255;

choice! {
    pub enum Trigger {
        Level,
        Edge,
    }
}

enumeration! {
    pub enum Polarity: u8 {
        ActiveHigh = 0,
        ActiveLow = 1,
        ActiveBoth = 2,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Signaling {
    pub trigger: Trigger,
    pub polarity: Polarity,
    pub is_shared: bool,
    pub is_wake_capable: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Placement {
    pub trigger: u32,
    pub polarity: [u32; 2],
    pub sharing: u32,
    pub wake: u32,
}

impl Signaling {
    const BRIEF: Self = Self {
        trigger: Trigger::Edge,
        polarity: Polarity::ActiveHigh,
        is_shared: false,
        is_wake_capable: false,
    };

    pub(crate) fn unpack(flags: u64, placement: Placement) -> Self {
        let [low, high] = placement.polarity;
        Self {
            trigger: extract(flags, placement.trigger, placement.trigger),
            polarity: extract(flags, low, high),
            is_shared: extract(flags, placement.sharing, placement.sharing),
            is_wake_capable: extract(flags, placement.wake, placement.wake),
        }
    }

    pub(crate) fn pack(self, placement: Placement) -> Result<u64> {
        let [low, high] = placement.polarity;
        Ok(insert(self.trigger, placement.trigger, placement.trigger)?
            | insert(self.polarity, low, high)?
            | insert(self.is_shared, placement.sharing, placement.sharing)?
            | insert(self.is_wake_capable, placement.wake, placement.wake)?)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Interrupts {
    pub lines: u16,
    pub signaling: Signaling,
    pub is_brief: bool,
}

impl Interrupts {
    pub fn numbers(&self) -> impl Iterator<Item = u32> + use<> {
        let lines = u32::from(self.lines);
        (0..u16::BITS).filter(move |number| lines.wrapping_shr(*number) & 1 != 0)
    }
}

impl Layout<'_> for Interrupts {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        let lines = reader.read()?;
        let flags: Option<u8> = reader.read()?;
        Ok(Self {
            lines,
            signaling: flags.map_or(Signaling::BRIEF, |flags| {
                Signaling::unpack(flags.into(), LEGACY)
            }),
            is_brief: flags.is_none(),
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&self.lines)?;
        if self.is_brief {
            return if self.signaling == Signaling::BRIEF {
                Ok(())
            } else {
                Err(Error::ValueOutOfRange)
            };
        }
        write_byte(self.signaling.pack(LEGACY)?, writer)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExtendedInterrupts<'data> {
    pub signaling: Signaling,
    pub is_consumer: bool,
    pub numbers: List<'data, u32>,
    pub source: Option<Source<'data>>,
}

impl ExtendedInterrupts<'_> {
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        let mut numbers = self.numbers.iter();
        let is_countable = numbers.clone().nth(MOST_NUMBERS).is_none();
        let mut is_selection = is_countable && !self.numbers.is_empty();
        while let Some(number) = numbers.next().filter(|_| is_selection) {
            is_selection = numbers.clone().all(|other| other != number);
        }
        is_selection
    }
}

impl<'data> Layout<'data> for ExtendedInterrupts<'data> {
    fn decode(reader: &mut Reader<'data>) -> Result<Self> {
        let [flags, count] = reader.array()?;
        let length = usize::from(count).saturating_mul(size_of::<u32>());
        Ok(Self {
            signaling: Signaling::unpack(flags.into(), EXTENDED),
            is_consumer: extract(flags.into(), CONSUMER, CONSUMER),
            numbers: List::from_reader(&reader.split(length)?),
            source: reader.read()?,
        })
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        let consumer = insert(self.is_consumer, CONSUMER, CONSUMER)?;
        write_byte(self.signaling.pack(EXTENDED)? | consumer, writer)?;
        let count = self.numbers.iter().count();
        writer.write(&u8::try_from(count)?)?;
        writer.write(&self.numbers)?;
        writer.write(&self.source)
    }
}

fn write_byte(value: u64, writer: &mut Writer<'_>) -> Result<()> {
    writer.write(&u8::try_from(value)?)
}
