// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Where an installation goes on a disk, and how large its partitions are.
//!
//! Veda takes up to three partitions ([`crate::kinds`]): its system, its
//! home, and its language models where there is room for them. Its loader
//! goes on the disk's EFI system partition, beside the other systems'; a
//! disk without one gets one.
//!
//! An installation is one of three:
//!
//! * **beside what is there** ([`room`], then [`Room::plan`]): in the
//!   largest free space of the disk, as much of it as the person gives.
//!   Nothing that exists is moved, shrunk or removed: space is free
//!   because the person freed it, with the tools of the system it was
//!   taken from;
//! * **on the whole disk** ([`whole_disk`]): a new table, a new EFI system
//!   partition, and Veda in all the rest;
//! * **over the Veda already there** ([`present`]): its system partition
//!   written anew, its home and its models kept.
//!
//! Everything begins and ends on a mebibyte ([`ALIGN`]), as every system
//! has aligned partitions since disks of 4096-byte sectors: whatever the
//! disk's sectors are, a partition starts on one of them.

use crate::gpt::{GptError, NewPartition, Table};
use crate::kinds::{self, Kind};
use crate::{GIB, Guid, MIB, Span};

/// What partitions begin and end on, in bytes.
pub const ALIGN: u64 = MIB;
/// The least a system partition is.
pub const SYSTEM_LEAST: u64 = 2 * GIB;
/// The least a home partition is.
pub const HOME_LEAST: u64 = 4 * GIB;
/// The least and the most a model partition is: less would hold no model
/// worth fetching, and the most holds every model of the catalogue.
pub const MODELS_LEAST: u64 = 8 * GIB;
pub const MODELS_MOST: u64 = 128 * GIB;
/// The room a system partition has beside its files: the file system's own
/// tables and the logs.
const SYSTEM_SLACK: u64 = 256 * MIB;

fn mib_down(bytes: u64) -> u64 {
    bytes / MIB * MIB
}

/// The size of the system partition for a system of `payload` bytes (its
/// kernel and its image): room for two, so that a later system can be
/// written beside the one that runs.
pub fn system_bytes(payload: u64) -> u64 {
    (2 * payload + SYSTEM_SLACK).next_multiple_of(MIB).max(SYSTEM_LEAST)
}

/// The least a system partition can be for a system of `payload` bytes to
/// be written over the one there.
pub fn system_least(payload: u64) -> u64 {
    (payload + SYSTEM_SLACK / 2).next_multiple_of(MIB)
}

/// The size of a new EFI system partition on a disk of `disk` bytes: what
/// the systems that may come to share it ask for where there is room.
pub fn esp_bytes(disk: u64) -> u64 {
    if disk >= 64 * GIB { GIB } else { 512 * MIB }
}

/// The least space Veda takes, for a system of `payload` bytes.
pub fn least(payload: u64) -> u64 {
    system_bytes(payload) + HOME_LEAST
}

/// The sizes of Veda's partitions, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizes {
    pub system: u64,
    pub home: u64,
    /// 0: no model partition.
    pub models: u64,
}

/// How `total` bytes are divided, for a system of `payload` bytes: the
/// system partition first, then a quarter of the rest to the models,
/// within their bounds, and what remains to the home; all of the rest to
/// the home where it would otherwise have less than the models. `None` if
/// `total` is less than [`least`].
pub fn split(total: u64, payload: u64) -> Option<Sizes> {
    let total = mib_down(total);
    let system = system_bytes(payload);
    let rest = total.checked_sub(system).filter(|&rest| rest >= HOME_LEAST)?;
    let models = mib_down(rest / 4).clamp(MODELS_LEAST, MODELS_MOST);
    let models = if rest < 2 * models { 0 } else { models };
    Some(Sizes { system, home: rest - models, models })
}

/// Why an installation has nowhere to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanError {
    /// Veda is on the disk already.
    VedaPresent,
    /// No free space is large enough: the largest there is, and what Veda
    /// needs, in bytes.
    NoRoom {
        largest: u64,
        needed: u64,
    },
    /// The table has too few free entries.
    TableFull,
    Table(GptError),
}

impl core::fmt::Display for PlanError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            PlanError::VedaPresent => f.write_str("Veda is on the disk already"),
            PlanError::NoRoom { largest, needed } => write!(
                f,
                "Veda needs {} MiB of free space, and the largest there is has {} MiB",
                needed / MIB,
                largest / MIB
            ),
            PlanError::TableFull => f.write_str("the disk's partition table has no room for Veda's partitions"),
            PlanError::Table(e) => write!(f, "{e}"),
        }
    }
}

/// The EFI system partition of an installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Esp {
    /// The one the disk has: which entry of its table.
    Existing(usize),
    /// A new one, there.
    New(Span),
}

/// Where an installation's partitions go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub esp: Esp,
    pub system: Span,
    pub home: Span,
    pub models: Option<Span>,
}

/// The GUIDs of an installation's new partitions, each from a random
/// generator ([`Guid::random`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guids {
    pub esp: Guid,
    pub system: Guid,
    pub home: Guid,
    pub models: Guid,
}

impl Plan {
    /// Adds the plan's partitions to `table`.
    pub fn apply(&self, table: &mut Table, guids: &Guids) -> Result<(), GptError> {
        let mut new = alloc::vec::Vec::new();
        if let Esp::New(span) = self.esp {
            new.push((kinds::EFI_SYSTEM, guids.esp, span, kinds::EFI_SYSTEM_NAME));
        }
        new.push((kinds::VEDA_SYSTEM, guids.system, self.system, kinds::VEDA_SYSTEM_NAME));
        new.push((kinds::VEDA_HOME, guids.home, self.home, kinds::VEDA_HOME_NAME));
        if let Some(span) = self.models {
            new.push((kinds::VEDA_MODELS, guids.models, span, kinds::VEDA_MODELS_NAME));
        }
        for (type_guid, guid, span, name) in new {
            table.add(&NewPartition { type_guid, guid, span, name })?;
        }
        Ok(())
    }
}

/// The free space an installation beside what is there would go in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    /// The free space: the largest of the disk.
    pub region: Span,
    /// The disk's EFI system partition, if it has one.
    pub esp: Option<usize>,
    /// The bytes of the new one, if it has none.
    pub new_esp: u64,
    /// The least and the most bytes Veda's own partitions can have there.
    pub least: u64,
    pub most: u64,
    sector_size: u32,
    payload: u64,
}

/// The room on the disk of `table` for an installation beside what is
/// there, of a system of `payload` bytes.
pub fn room(table: &Table, payload: u64) -> Result<Room, PlanError> {
    let partitions = table.partitions();
    if partitions.iter().any(|p| Kind::of(&p.type_guid).is_veda()) {
        return Err(PlanError::VedaPresent);
    }
    let sector = table.sector_size() as u64;
    let esp = partitions.iter().find(|p| Kind::of(&p.type_guid) == Kind::EfiSystem).map(|p| p.index);
    let new_esp = if esp.is_some() { 0 } else { esp_bytes(table.sectors() * sector) };
    let needed = least(payload) + new_esp;
    let region = table.free(ALIGN / sector).into_iter().max_by_key(|s| s.sectors());
    let largest = region.map_or(0, |s| s.sectors() * sector);
    let Some(region) = region.filter(|_| largest >= needed) else {
        return Err(PlanError::NoRoom { largest, needed });
    };
    // The system, the home, perhaps the models, perhaps the EFI system
    // partition.
    if table.free_entries() < 3 + usize::from(esp.is_none()) {
        return Err(PlanError::TableFull);
    }
    Ok(Room {
        region,
        esp,
        new_esp,
        least: least(payload),
        most: largest - new_esp,
        sector_size: table.sector_size(),
        payload,
    })
}

impl Room {
    /// Where the partitions go when Veda is given `space` bytes of the
    /// room (as near as its bounds allow): from the start of the free
    /// space on, one after the other.
    pub fn plan(&self, space: u64) -> Plan {
        let sector = self.sector_size as u64;
        let sizes = split(space.clamp(self.least, self.most), self.payload).unwrap_or(Sizes {
            system: system_bytes(self.payload),
            home: HOME_LEAST,
            models: 0,
        });
        let mut next = self.region.first;
        let mut take = |bytes: u64| {
            let span = Span { first: next, last: next + bytes / sector - 1 };
            next = span.last + 1;
            span
        };
        let esp = match self.esp {
            Some(index) => Esp::Existing(index),
            None => Esp::New(take(self.new_esp)),
        };
        let system = take(sizes.system);
        let home = take(sizes.home);
        let models = (sizes.models > 0).then(|| take(sizes.models));
        Plan { esp, system, home, models }
    }
}

/// A new table for a disk given to Veda whole, and where its partitions
/// go: a new EFI system partition, and Veda in all the rest.
pub fn whole_disk(sector_size: u32, sectors: u64, payload: u64, disk_guid: Guid) -> Result<(Table, Plan), PlanError> {
    let table = Table::new(sector_size, sectors, disk_guid).map_err(PlanError::Table)?;
    let room = room(&table, payload)?;
    let plan = room.plan(room.most);
    Ok((table, plan))
}

/// The partitions of a Veda that is on a disk: which entries of its table
/// they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Present {
    pub esp: Option<usize>,
    pub system: usize,
    pub home: usize,
    pub models: Option<usize>,
}

/// The Veda on the disk of `table`, if one is there whole: its system and
/// its home (the first of each, should the disk have more).
pub fn present(table: &Table) -> Option<Present> {
    let partitions = table.partitions();
    let first = |kind: Kind| partitions.iter().find(|p| Kind::of(&p.type_guid) == kind).map(|p| p.index);
    Some(Present {
        esp: first(Kind::EfiSystem),
        system: first(Kind::VedaSystem)?,
        home: first(Kind::VedaHome)?,
        models: first(Kind::VedaModels),
    })
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/disks/layout/tests.rs"]
mod tests;
