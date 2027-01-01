// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Everything the machine may ask of its host: every service has a safe default except the clock.

use crate::bytecode::attribute::AccessAttribute;
use crate::foundation::address::AddressSpace;
use crate::foundation::error::{Error, Result};
use crate::foundation::platform::Platform;
use crate::foundation::text::Text;
use crate::machine::definition::Definition;
use crate::machine::namespace::Node;
use crate::machine::object::Object;
use crate::table::system::header::Header;

pub const INTERFACES: &[&str] = &[
    "Windows 2000",
    "Windows 2001",
    "Windows 2001 SP1",
    "Windows 2001.1",
    "Windows 2001 SP2",
    "Windows 2001.1 SP1",
    "Windows 2006",
    "Windows 2006.1",
    "Windows 2006 SP1",
    "Windows 2006 SP2",
    "Windows 2009",
    "Windows 2012",
    "Windows 2013",
    "Windows 2015",
    "Windows 2016",
    "Windows 2017",
    "Windows 2017.2",
    "Windows 2018",
    "Windows 2018.2",
    "Windows 2019",
    "Windows 2020",
    "Windows 2021",
    "Windows 2022",
    "Module Device",
    "Processor Device",
    "3.0 Thermal Model",
    "3.0 _SCP Extensions",
    "Processor Aggregator Device",
    "Extended Address Space Descriptor",
];

pub trait Host: Platform {
    fn notify(&mut self, node: Node, value: u64) {
        let _ = (node, value);
    }

    fn debug(&mut self, object: Object<'_>) {
        let _ = object;
    }

    fn fatal(&mut self, kind: u8, code: u32, argument: u64) {
        let _ = (kind, code, argument);
    }

    fn breakpoint(&mut self) {}

    fn supports(&mut self, interface: Text<'_>) -> bool {
        INTERFACES.iter().any(|supported| interface == *supported)
    }

    fn acquire_global_lock(&mut self) -> Result<()> {
        Ok(())
    }

    fn release_global_lock(&mut self) {}

    fn find_table(&mut self, query: TableQuery<'_>) -> Option<PhysicalTable> {
        let _ = query;
        None
    }

    fn exchange(&mut self, transaction: Transaction<'_>) -> Result<()> {
        let _ = transaction;
        Err(Error::Unsupported)
    }

    fn loaded(&mut self, definition: Definition) {
        let _ = definition;
    }

    fn unloaded(&mut self, definition: Definition) {
        let _ = definition;
    }

    fn diagnose(&mut self, fault: Fault) {
        let _ = fault;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableQuery<'data> {
    pub signature: Text<'data>,
    pub manufacturer: Text<'data>,
    pub product: Text<'data>,
}

impl TableQuery<'_> {
    #[must_use]
    pub fn matches(&self, header: &Header) -> bool {
        let names = |wanted: Text<'_>, field: &[u8]| {
            let [wanted, field] =
                [wanted.bytes(), field].map(|text| text.iter().take_while(|letter| **letter != 0));
            wanted.eq(field)
        };
        let accepts = |wanted, field: &[u8]| names(wanted, &[]) || names(wanted, field);
        names(self.signature, &header.signature.bytes())
            && accepts(self.manufacturer, &header.identity.manufacturer.bytes())
            && accepts(self.product, &header.identity.product.bytes())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PhysicalTable {
    pub address: u64,
    pub length: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    Read,
    Write,
}

#[derive(Debug)]
pub struct Transaction<'data> {
    pub region: Node,
    pub space: AddressSpace,
    pub direction: Direction,
    pub address: u64,
    pub offset: u32,
    pub bits: u32,
    pub attribute: AccessAttribute,
    pub access_length: u8,
    pub connection: &'data [u8],
    pub buffer: &'data mut [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fault {
    pub error: Error,
    pub method: Option<Node>,
    pub definition: Option<Definition>,
    pub offset: usize,
}
