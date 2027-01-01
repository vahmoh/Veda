// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The simple ranges of memory and ports, given in bytes whatever their form.

use crate::foundation::bits::choice;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;

const WRITABLE: u8 = 0x01;
const WIDE: u8 = 0x01;
const PAGE_SHIFT: u32 = 8;
const LARGEST_COMPACT_ALIGNMENT: u32 = 0x1_0000;
const LAST_FIXED_PORT: u16 = 0x03FF;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MemoryForm {
    Bits24,
    #[default]
    Bits32,
    Fixed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryRange {
    pub form: MemoryForm,
    pub is_writable: bool,
    pub minimum: u32,
    pub maximum: u32,
    pub alignment: u32,
    pub length: u32,
}

impl MemoryRange {
    #[must_use]
    pub const fn is_consistent(&self) -> bool {
        self.minimum <= self.maximum
    }

    #[must_use]
    pub const fn admits(&self, start: u32) -> bool {
        is_step(start, self.minimum, self.maximum, self.alignment)
    }

    pub(crate) fn decode(form: MemoryForm, reader: &mut Reader<'_>) -> Result<Self> {
        let is_writable = reader.read::<u8>()? & WRITABLE != 0;
        let [minimum, maximum, alignment, length] = match form {
            MemoryForm::Bits24 => {
                let [minimum, maximum, alignment, length] = read_all::<u16, 4>(reader)?;
                let scale = |value: u16| u32::from(value).wrapping_shl(PAGE_SHIFT);
                let alignment = match alignment {
                    0 => LARGEST_COMPACT_ALIGNMENT,
                    _ => alignment.into(),
                };
                [scale(minimum), scale(maximum), alignment, scale(length)]
            }
            MemoryForm::Bits32 => read_all(reader)?,
            MemoryForm::Fixed => {
                let [address, length] = read_all(reader)?;
                [address, address, 1, length]
            }
        };
        Ok(Self {
            form,
            is_writable,
            minimum,
            maximum,
            alignment,
            length,
        })
    }

    pub(crate) fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&if self.is_writable { WRITABLE } else { 0 })?;
        let fields = [self.minimum, self.maximum, self.alignment, self.length];
        match self.form {
            MemoryForm::Bits24 => {
                let [minimum, maximum, _, length] =
                    fields.map(|value| value.rotate_right(PAGE_SHIFT));
                let alignment = match self.alignment {
                    0 => return Err(Error::ValueOutOfRange),
                    LARGEST_COMPACT_ALIGNMENT => 0,
                    alignment => alignment,
                };
                [minimum, maximum, alignment, length]
                    .iter()
                    .try_for_each(|value| writer.write(&u16::try_from(*value)?))
            }
            MemoryForm::Bits32 => fields.iter().try_for_each(|value| writer.write(value)),
            MemoryForm::Fixed if self.minimum == self.maximum && self.alignment == 1 => {
                writer.write(&self.minimum)?;
                writer.write(&self.length)
            }
            MemoryForm::Fixed => Err(Error::ValueOutOfRange),
        }
    }
}

const fn is_step(start: u32, minimum: u32, maximum: u32, alignment: u32) -> bool {
    let Some(distance) = start.checked_sub(minimum) else {
        return false;
    };
    let is_aligned = distance == 0 || matches!(distance.checked_rem(alignment), Some(0));
    start <= maximum && is_aligned
}

fn read_all<'data, Value: Layout<'data> + Default + Copy, const COUNT: usize>(
    reader: &mut Reader<'data>,
) -> Result<[Value; COUNT]> {
    let mut values = [Value::default(); COUNT];
    for value in &mut values {
        *value = reader.read()?;
    }
    Ok(values)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PortForm {
    #[default]
    Relocatable,
    Fixed,
}

choice! {
    pub enum PortDecoding {
        Bits10,
        Bits16,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PortRange {
    pub form: PortForm,
    pub decoding: PortDecoding,
    pub minimum: u16,
    pub maximum: u16,
    pub alignment: u8,
    pub length: u8,
}

impl PortRange {
    #[must_use]
    pub const fn is_consistent(&self) -> bool {
        let is_fixed = matches!(self.form, PortForm::Fixed);
        self.minimum <= self.maximum && (!is_fixed || self.maximum <= LAST_FIXED_PORT)
    }

    #[must_use]
    pub fn admits(&self, start: u16) -> bool {
        let [start, minimum, maximum] = [start, self.minimum, self.maximum].map(u32::from);
        is_step(start, minimum, maximum, self.alignment.into())
    }

    pub(crate) fn decode(form: PortForm, reader: &mut Reader<'_>) -> Result<Self> {
        match form {
            PortForm::Relocatable => {
                let is_wide = reader.read::<u8>()? & WIDE != 0;
                Ok(Self {
                    form,
                    decoding: if is_wide {
                        PortDecoding::Bits16
                    } else {
                        PortDecoding::Bits10
                    },
                    minimum: reader.read()?,
                    maximum: reader.read()?,
                    alignment: reader.read()?,
                    length: reader.read()?,
                })
            }
            PortForm::Fixed => {
                let address = reader.read()?;
                Ok(Self {
                    form,
                    decoding: PortDecoding::Bits10,
                    minimum: address,
                    maximum: address,
                    alignment: 1,
                    length: reader.read()?,
                })
            }
        }
    }

    pub(crate) fn encode(self, writer: &mut Writer<'_>) -> Result<()> {
        match self.form {
            PortForm::Relocatable => {
                let is_wide = self.decoding == PortDecoding::Bits16;
                writer.write(&if is_wide { WIDE } else { 0 })?;
                writer.write(&self.minimum)?;
                writer.write(&self.maximum)?;
                writer.append(&[self.alignment, self.length])
            }
            PortForm::Fixed
                if self.minimum == self.maximum
                    && self.alignment == 1
                    && self.decoding == PortDecoding::Bits10 =>
            {
                writer.write(&self.minimum)?;
                writer.write(&self.length)
            }
            PortForm::Fixed => Err(Error::ValueOutOfRange),
        }
    }
}
