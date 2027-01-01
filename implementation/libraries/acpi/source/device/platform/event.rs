// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Event sources as devices: general purpose blocks, interrupts and the embedded controller.

use crate::foundation::error::Result;
use crate::foundation::writer::Writer;
use crate::machine::object::Object;
use crate::machine::query::{Device, interface};
use crate::machine::shape::{Named, Shape, package, terms};

package! {
    pub struct BlockEvent<'data> {
        block: Named<'data>,
        event: u32,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventSource<'data> {
    Fixed(u32),
    Block(BlockEvent<'data>),
}

impl<'data> Shape<'data> for EventSource<'data> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        match object {
            Object::Package(_) => object.read().map(Self::Block),
            _ => object.read().map(Self::Fixed),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::Fixed(event) => event.declare(writer),
            Self::Block(event) => event.declare(writer),
        }
    }
}

terms!(EventSource<'data>,);

interface! {
    pub struct EmbeddedControllerDevice {
        event_source<'machine>() -> EventSource<'machine> = b"_GPE",
    }
}

interface! {
    pub struct GenericEventDevice {
        handle_interrupt(interrupt: u32) = b"_EVT",
    }
}

interface! {
    Device {
        wake_source() -> Option<u32> = b"_SWS",
    }
}
