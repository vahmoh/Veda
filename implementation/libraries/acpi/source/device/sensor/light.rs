// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Light sensors: brightness and color of the surroundings, and the answer of the displays.

use crate::bytecode::assembly::Term;
use crate::bytecode::operation::Argument;
use crate::bytecode::token::Token;
use crate::foundation::bits::{Bits, bits, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::writer::Writer;
use crate::machine::object::Object;
use crate::machine::query::interface;
use crate::machine::sequence::Sequence;
use crate::machine::shape::{Shape, UNKNOWN, assemble, package};

enumeration! {
    pub enum LightNotification: u64 {
        IlluminanceChange = 0x80,
        ColorChange = 0x81,
        ResponseChange = 0x82,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightReading<Value> {
    BelowRange,
    Measured(Value),
    AboveRange,
}

impl<'data, Value: Bits> Shape<'data> for LightReading<Value> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        Ok(match object.read()? {
            0 => Self::BelowRange,
            UNKNOWN.. => Self::AboveRange,
            value => Self::Measured(Value::unpack(value)),
        })
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&Token::Integer(match self {
            Self::BelowRange => 0,
            Self::Measured(value) => match value.pack()? {
                number @ 1..UNKNOWN => number,
                _ => return Err(Error::ValueOutOfRange),
            },
            Self::AboveRange => u64::MAX,
        }))
    }
}

impl<Value: Bits> Term for LightReading<Value> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        assemble(self, place, writer)
    }
}

bits! {
    pub struct Chromaticity: u32 {
        y_ten_thousandths: u16 = 0..=15,
        x_ten_thousandths: u16 = 16..=31,
    }
}

package! {
    pub struct LightResponse {
        brightness_percent: u32,
        illuminance_lux: u32,
    }
}

interface! {
    pub struct LightSensor {
        illuminance_lux() -> LightReading<u32> = b"_ALI",
        color_temperature_kelvins() -> LightReading<u32> = b"_ALT",
        chromaticity() -> LightReading<Chromaticity> = b"_ALC",
        responses<'machine>() -> Sequence<'machine, LightResponse> = b"_ALR",
        polling_tenths_of_seconds() -> u32 = b"_ALP",
    }
}
