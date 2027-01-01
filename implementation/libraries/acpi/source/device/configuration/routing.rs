// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Interrupt routing: how the pins of every slot reach global interrupts or programmable links.

use crate::bytecode::field::enclose;
use crate::device::identity::address::SlotAddress;
use crate::foundation::bits::enumeration;
use crate::foundation::error::Result;
use crate::foundation::writer::Writer;
use crate::machine::object::Object;
use crate::machine::query::interface;
use crate::machine::sequence::Sequence;
use crate::machine::shape::{Elements, Named, Shape, open_package, terms};

const ELEMENTS: usize = 4;

enumeration! {
    pub enum InterruptPin: u8 {
        A = 0,
        B = 1,
        C = 2,
        D = 3,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterruptSource<'data> {
    Global(u32),
    Link { device: Named<'data>, index: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterruptRoute<'data> {
    pub address: SlotAddress,
    pub pin: InterruptPin,
    pub source: InterruptSource<'data>,
}

impl<'data> Shape<'data> for InterruptRoute<'data> {
    const IS_PACKAGE: bool = true;

    fn from_object(object: Object<'data>) -> Result<Self> {
        let mut elements = Elements::open(object)?;
        let (address, pin) = (elements.take()?, elements.take()?);
        let source = match (elements.take()?, elements.take()?) {
            (Object::Integer(_), index @ Object::Integer(_)) => {
                InterruptSource::Global(index.read()?)
            }
            (index @ Object::Integer(_), device) | (device, index) => InterruptSource::Link {
                device: device.read()?,
                index: index.read()?,
            },
        };
        Ok(Self {
            address,
            pin,
            source,
        })
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        let start = open_package(ELEMENTS, writer)?;
        self.address.declare(writer)?;
        self.pin.declare(writer)?;
        match self.source {
            InterruptSource::Global(index) => {
                0_u8.declare(writer)?;
                index.declare(writer)?;
            }
            InterruptSource::Link { device, index } => {
                device.declare(writer)?;
                index.declare(writer)?;
            }
        }
        enclose(start, writer)
    }
}

terms!(InterruptRoute<'data>,);

interface! {
    pub struct PeripheralBus {
        interrupt_routes<'machine>() -> Sequence<'machine, InterruptRoute<'machine>> = b"_PRT",
    }
}
