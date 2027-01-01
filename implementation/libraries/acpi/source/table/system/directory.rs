// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The root tables (RSDT and XSDT) and the directory that finds every other table through them.

use crate::foundation::checksum;
use crate::foundation::error::{Error, Result};
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::record;
use crate::table::system::fixed::FixedDescription;
use crate::table::system::header::{Description, HEADER_LENGTH, Header, Table};
use crate::table::system::pointer::RootPointer;

const DIFFERENTIATED: [u8; 4] = *b"DSDT";
const SECONDARY: [[u8; 4]; 2] = [*b"SSDT", *b"PSDT"];

record! {
    pub struct RootTable<'data> {
        addresses: List<'data, u32>,
    }
}

record! {
    pub struct ExtendedRootTable<'data> {
        addresses: List<'data, u64>,
    }
}

impl<'data> Description<'data> for RootTable<'data> {
    const SIGNATURE: [u8; 4] = *b"RSDT";
    const REVISION: u8 = 1;
}

impl<'data> Description<'data> for ExtendedRootTable<'data> {
    const SIGNATURE: [u8; 4] = *b"XSDT";
    const REVISION: u8 = 1;
}

pub trait PhysicalMemory<'data> {
    fn view(&self, address: u64, length: usize) -> Option<&'data [u8]>;
}

impl<'data, View: Fn(u64, usize) -> Option<&'data [u8]>> PhysicalMemory<'data> for View {
    fn view(&self, address: u64, length: usize) -> Option<&'data [u8]> {
        self(address, length)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'data> {
    pub address: u64,
    pub header: Header,
    pub bytes: &'data [u8],
}

#[derive(Clone, Copy, Debug)]
pub struct Directory<'data, Memory> {
    memory: Memory,
    root: Root<'data>,
}

#[derive(Clone, Copy, Debug)]
struct Root<'data> {
    entry: Entry<'data>,
    legacy: List<'data, u32>,
    extended: List<'data, u64>,
}

impl<'data> Root<'data> {
    fn legacy(memory: &impl PhysicalMemory<'data>, address: u32) -> Result<Self> {
        let entry = read(memory, address.into())?;
        let table = Table::<RootTable<'_>>::parse_unverified(entry.bytes)?;
        Ok(Self {
            entry,
            legacy: table.content.addresses,
            extended: List::default(),
        })
    }

    fn extended(memory: &impl PhysicalMemory<'data>, address: u64) -> Result<Self> {
        let entry = read(memory, address)?;
        let table = Table::<ExtendedRootTable<'_>>::parse_unverified(entry.bytes)?;
        Ok(Self {
            entry,
            legacy: List::default(),
            extended: table.content.addresses,
        })
    }

    fn addresses(&self) -> impl Iterator<Item = Result<u64>> + use<'data> {
        let legacy = self.legacy.iter().map(|address| address.map(u64::from));
        let addresses = legacy.chain(self.extended.iter());
        addresses.filter(|address| *address != Ok(0))
    }

    fn merits(&self) -> [bool; 2] {
        let lists_tables = self.addresses().next().is_some();
        let is_sound = checksum::verify(self.entry.bytes).is_ok();
        [lists_tables, is_sound]
    }
}

impl<'data, Memory: PhysicalMemory<'data>> Directory<'data, Memory> {
    pub fn open(memory: Memory, pointer: u64) -> Result<Self> {
        let mut lengths = RootPointer::LENGTHS.into_iter();
        let bytes = lengths.find_map(|length| memory.view(pointer, length));
        let pointer = Reader::new(bytes.ok_or(Error::Unsupported)?).read()?;
        Self::from_pointer(memory, &pointer)
    }

    pub fn from_pointer(memory: Memory, pointer: &RootPointer) -> Result<Self> {
        let extended = pointer.extended_root_table;
        let extended = extended.map(|address| Root::extended(&memory, address));
        let root = match extended {
            Some(Ok(root)) if root.merits() == [true; 2] => root,
            _ => {
                let legacy = Root::legacy(&memory, pointer.root_table);
                let extended = extended.unwrap_or(legacy);
                let roots = [legacy, extended].into_iter().flatten();
                roots.max_by_key(Root::merits).map_or(extended, Ok)?
            }
        };
        Ok(Self { memory, root })
    }

    pub const fn root(&self) -> Entry<'data> {
        self.root.entry
    }

    pub fn entry(&self, address: u64) -> Result<Entry<'data>> {
        read(&self.memory, address)
    }

    pub fn entries(&self) -> impl Iterator<Item = Result<Entry<'data>>> {
        let addresses = self.root.addresses();
        addresses.map(|address| read(&self.memory, address?))
    }

    pub fn tables<Content: Description<'data>>(
        &self,
    ) -> impl Iterator<Item = Result<Table<Content>>> {
        let entries = self.entries_of::<Content>();
        entries.map(|entry| Table::parse(entry.bytes))
    }

    pub fn table<Content: Description<'data>>(&self) -> Result<Table<Content>> {
        self.tables().next().ok_or(Error::UndefinedName)?
    }

    pub fn definition_blocks(&self) -> impl Iterator<Item = Result<Entry<'data>>> {
        let others = self.entries().filter(|entry| {
            entry.is_ok_and(|entry| SECONDARY.contains(&entry.header.signature.bytes()))
        });
        core::iter::once(self.first_definition_block()).chain(others)
    }

    fn first_definition_block(&self) -> Result<Entry<'data>> {
        let mut descriptions = self.entries_of::<FixedDescription>();
        let description = descriptions.next().ok_or(Error::UndefinedName)?;
        let description = Table::<FixedDescription>::parse_unverified(description.bytes)?;
        let entry = self.entry(description.content.definition_block_address())?;
        if entry.header.signature.bytes() == DIFFERENTIATED {
            Ok(entry)
        } else {
            Err(Error::SignatureMismatch)
        }
    }

    fn entries_of<Content: Description<'data>>(&self) -> impl Iterator<Item = Entry<'data>> {
        let entries = self.entries().filter_map(Result::ok);
        entries.filter(|entry| entry.header.introduces::<Content>())
    }
}

fn read<'data>(memory: &impl PhysicalMemory<'data>, address: u64) -> Result<Entry<'data>> {
    if address == 0 {
        return Err(Error::UndefinedName);
    }
    let view = |length| memory.view(address, length).ok_or(Error::Unsupported);
    let header: Header = Reader::new(view(HEADER_LENGTH)?).read()?;
    let length = usize::try_from(header.length)?;
    let mut bytes = Reader::new(view(length.max(HEADER_LENGTH))?);
    Ok(Entry {
        address,
        header,
        bytes: header.bytes(&mut bytes)?.remaining(),
    })
}
