// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Quantities: numbers the firmware either states outright or exposes in a register.

use crate::foundation::address::GenericAddress;
use crate::foundation::error::{Error, Result};
use crate::foundation::platform::Platform;
use crate::foundation::writer::Writer;
use crate::hardware::register::Register;
use crate::machine::object::Object;
use crate::machine::shape::{Shape, terms};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    Number(u64),
    Register(GenericAddress),
}

impl Quantity {
    pub const ABSENT: Self = Self::Register(GenericAddress::ABSENT);

    #[must_use]
    pub fn is_present(&self) -> bool {
        *self != Self::ABSENT
    }

    pub fn read(&self, platform: &mut dyn Platform) -> Result<u64> {
        match self {
            Self::Number(number) => Ok(*number),
            Self::Register(address) => self.register(address)?.read(platform),
        }
    }

    pub fn write(&self, platform: &mut dyn Platform, value: u64) -> Result<()> {
        match self {
            Self::Number(_) => Err(Error::Unsupported),
            Self::Register(address) => self.register(address)?.write(platform, value),
        }
    }

    fn register(&self, address: &GenericAddress) -> Result<Register> {
        if self.is_present() {
            Register::new(address)
        } else {
            Err(Error::Unsupported)
        }
    }
}

impl Default for Quantity {
    fn default() -> Self {
        Self::ABSENT
    }
}

impl<'data> Shape<'data> for Quantity {
    fn from_object(object: Object<'data>) -> Result<Self> {
        match object {
            Object::Integer(number) => Ok(Self::Number(number)),
            _ => object.read().map(Self::Register),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::Number(number) => number.declare(writer),
            Self::Register(address) => address.declare(writer),
        }
    }
}

terms!(Quantity,);
