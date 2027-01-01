// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Identifiers: what a device is, what it can stand in for, and the search for devices by name.

use core::fmt::{self, Display, Formatter};

use crate::foundation::error::{Error, Result};
use crate::foundation::identifier::CompressedIdentifier;
use crate::foundation::text::Text;
use crate::foundation::writer::Writer;
use crate::machine::host::Host;
use crate::machine::namespace::{Node, Walk};
use crate::machine::object::{Object, ObjectType};
use crate::machine::query::{Device, interface};
use crate::machine::sequence::Sequence;
use crate::machine::shape::{Shape, package, terms};
use crate::machine::state::Machine;

const MARK: &[u8] = b"*";

#[derive(Clone, Copy, Debug)]
pub enum Identifier<'data> {
    Number(CompressedIdentifier),
    Text(Text<'data>),
}

impl Identifier<'_> {
    #[must_use]
    pub fn is(&self, name: &str) -> bool {
        match self {
            Self::Number(number) => number.characters().eq_ignore_ascii_case(name.as_bytes()),
            Self::Text(text) => text.bytes().eq_ignore_ascii_case(name.as_bytes()),
        }
    }

    #[must_use]
    pub fn is_any_of(&self, names: &[&str]) -> bool {
        names.iter().any(|name| self.is(name))
    }
}

impl PartialEq for Identifier<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Number(number), Self::Number(other)) => number == other,
            (Self::Text(text), Self::Text(other)) => {
                text.bytes().eq_ignore_ascii_case(other.bytes())
            }
            (Self::Number(number), Self::Text(text)) | (Self::Text(text), Self::Number(number)) => {
                text.bytes().eq_ignore_ascii_case(&number.characters())
            }
        }
    }
}

impl Eq for Identifier<'_> {}

impl Display for Identifier<'_> {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(number) => Display::fmt(number, formatter),
            Self::Text(text) => Display::fmt(text, formatter),
        }
    }
}

impl<'data> Shape<'data> for Identifier<'data> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        if let Object::Integer(_) = object {
            return object.read().map(Self::Number);
        }
        let mut bytes = object.read::<Text<'_>>()?.bytes();
        while let Some(rest) = bytes.strip_prefix(MARK) {
            bytes = rest;
        }
        Ok(Self::Text(Text::new(bytes)))
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::Number(number) => number.declare(writer),
            Self::Text(text) if text.bytes().starts_with(MARK) => Err(Error::InvalidText),
            Self::Text(text) => text.declare(writer),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UniqueIdentifier<'data> {
    Number(u64),
    Text(Text<'data>),
}

impl<'data> Shape<'data> for UniqueIdentifier<'data> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        match object {
            Object::Integer(number) => Ok(Self::Number(number)),
            _ => object.read().map(Self::Text),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::Number(number) => number.declare(writer),
            Self::Text(text) => text.declare(writer),
        }
    }
}

terms!(Identifier<'data>, UniqueIdentifier<'data>,);

package! {
    pub struct Class {
        category: u8,
        subcategory: u8,
        interface: u8,
    }
}

interface! {
    Device {
        hardware_identifier<'machine>() -> Identifier<'machine> = b"_HID",
        compatible_identifiers<'machine>() -> Sequence<'machine, Identifier<'machine>> = b"_CID",
        unique_identifier<'machine>() -> UniqueIdentifier<'machine> = b"_UID",
        subsystem_identifier<'machine>() -> Text<'machine> = b"_SUB",
        hardware_revision() -> u32 = b"_HRV",
        class() -> Class = b"_CLS",
    }
}

impl Device {
    pub fn is_any_of(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        names: &[&str],
    ) -> Result<bool> {
        let judge = |identifier: Identifier<'_>| identifier.is_any_of(names).then_some(());
        let answer = self.identify(machine, host, judge)?;
        Ok(answer.is_some())
    }

    pub(crate) fn identify<Answer>(
        self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
        judge: impl Fn(Identifier<'_>) -> Option<Answer>,
    ) -> Result<Option<Answer>> {
        let hardware = self.hardware_identifier(machine, host)?;
        if let Some(answer) = hardware.and_then(&judge) {
            return Ok(Some(answer));
        }
        let compatible = self.compatible_identifiers(machine, host)?;
        for identifier in compatible.unwrap_or_default() {
            if let Some(answer) = judge(identifier?) {
                return Ok(Some(answer));
            }
        }
        Ok(None)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Search<'names> {
    walk: Walk,
    names: &'names [&'names str],
}

impl<'names> Search<'names> {
    #[must_use]
    pub const fn new(names: &'names [&'names str]) -> Self {
        Self {
            walk: Walk::new(Node::ROOT),
            names,
        }
    }

    pub fn next(
        &mut self,
        machine: &mut Machine<'_>,
        host: &mut dyn Host,
    ) -> Result<Option<Device>> {
        while let Some(node) = self.walk.next(machine) {
            if machine.kind(node) != Ok(ObjectType::Device) {
                continue;
            }
            let device = Device::new(node);
            let status = device.status(machine, host)?;
            if !status.is_present && !status.is_functioning {
                self.walk.skip_children();
            } else if status.is_present && device.is_any_of(machine, host, self.names)? {
                return Ok(Some(device));
            }
        }
        Ok(None)
    }
}
