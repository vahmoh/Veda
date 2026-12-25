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
mod tests {
    use super::*;
    use std::vec::Vec;

    /// A system the size of today's: 600 MiB.
    const PAYLOAD: u64 = 600 * MIB;
    const SECTOR: u64 = 512;

    fn guids() -> Guids {
        Guids {
            esp: Guid::random([1; 16]),
            system: Guid::random([2; 16]),
            home: Guid::random([3; 16]),
            models: Guid::random([4; 16]),
        }
    }

    /// A disk of `gib` GiB with partitions of `kinds` at the mebibytes
    /// given (first, length).
    fn disk(gib: u64, parts: &[(Guid, u64, u64)]) -> Table {
        let mut table = Table::new(512, gib * GIB / SECTOR, Guid::random([9; 16])).unwrap();
        for (i, &(type_guid, at, len)) in parts.iter().enumerate() {
            let span = Span { first: at * MIB / SECTOR, last: (at + len) * MIB / SECTOR - 1 };
            let guid = Guid::random([0x10 + i as u8; 16]);
            table.add(&NewPartition { type_guid, guid, span, name: "there" }).unwrap();
        }
        table
    }

    const WINDOWS: Guid = Guid::new(0xEBD0A0A2, 0xB9E5, 0x4433, [0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7]);

    #[test]
    fn space_is_divided_between_the_system_the_home_and_the_models() {
        assert_eq!(system_bytes(PAYLOAD), 2 * GIB);
        // A system that outgrows two gibibytes gets room for two of itself.
        assert_eq!(system_bytes(1500 * MIB), 3256 * MIB);
        assert_eq!(least(PAYLOAD), 6 * GIB);
        assert_eq!(split(6 * GIB - 1, PAYLOAD), None);
        let divided = |total| split(total, PAYLOAD).map(|s| (s.system / MIB, s.home / MIB, s.models / MIB));
        let gib = |home: u64, models: u64| Some((2 * 1024, home * 1024, models * 1024));
        // The home alone, until it can have as much as the least the models
        // take.
        assert_eq!(divided(6 * GIB), gib(4, 0));
        assert_eq!(divided(18 * GIB - 1), Some((2 * 1024, 16 * 1024 - 1, 0)));
        assert_eq!(divided(18 * GIB), gib(8, 8));
        // Their least, while a quarter is less; a quarter; and their most.
        assert_eq!(divided(33 * GIB), gib(23, 8));
        assert_eq!(divided(34 * GIB), gib(24, 8));
        assert_eq!(divided(102 * GIB), gib(75, 25));
        assert_eq!(divided(514 * GIB), gib(384, 128));
        assert_eq!(divided(1026 * GIB), gib(896, 128));
        // Of any size: every byte given is used, to the mebibyte, and each
        // keeps its bounds.
        for total in (6 * GIB..700 * GIB).step_by(((GIB / 3) | 1) as usize) {
            let s = split(total, PAYLOAD).unwrap();
            assert_eq!(s.system + s.home + s.models, mib_down(total));
            assert!([s.system, s.home, s.models].iter().all(|b| b % MIB == 0));
            assert!(s.home >= HOME_LEAST.max(s.models), "{total}: {s:?}");
            assert!(s.models == 0 || (MODELS_LEAST..=MODELS_MOST).contains(&s.models), "{total}: {s:?}");
        }
    }

    #[test]
    fn a_disk_given_to_veda_whole_is_mostly_the_homes() {
        // As disks are sold, in GB, with what the home and the models get,
        // in GiB.
        for (disk, home, models) in
            [(16, 12, 0), (32, 19, 8), (64, 43, 14), (256, 177, 59), (512, 355, 118), (1000, 800, 128)]
        {
            let sectors = disk * 1_000_000_000 / SECTOR;
            let (mut table, plan) = whole_disk(512, sectors, PAYLOAD, Guid::random([9; 16])).unwrap();
            let gib = |span: Span| (span.sectors() * SECTOR + GIB / 2) / GIB;
            assert_eq!((gib(plan.home), plan.models.map_or(0, gib)), (home, models), "{disk} GB");
            // One after the other, none over another, and nothing left.
            let Esp::New(esp) = plan.esp else { panic!("no new EFI system partition") };
            let mut next = 2048;
            for span in [Some(esp), Some(plan.system), Some(plan.home), plan.models].into_iter().flatten() {
                assert_eq!(span.first, next, "{disk} GB");
                assert!(span.last > span.first);
                next = span.last + 1;
            }
            plan.apply(&mut table, &guids()).unwrap();
            assert_eq!(table.free(ALIGN / SECTOR), [], "{disk} GB");
        }
    }

    #[test]
    fn veda_goes_in_the_largest_free_space_beside_what_is_there() {
        // Windows as its setup lays it out, shrunk to leave 100 GiB free
        // before its recovery partition: an EFI system partition of 100
        // MiB, 16 MiB reserved, C:, and recovery at the end.
        let recovery = Guid::new(0xDE94BBA4, 0x06D1, 0x4D40, [0xA1, 0x6A, 0xBF, 0xD5, 0x01, 0x79, 0xD6, 0xAC]);
        let reserved = Guid::new(0xE3C9E316, 0x0B5C, 0x4DB8, [0x81, 0x7D, 0xF9, 0x2D, 0xF0, 0x02, 0x15, 0xAE]);
        let end = 256 * 1024 - 1024;
        let c = 150 * 1024 - 117;
        let table =
            disk(256, &[(kinds::EFI_SYSTEM, 1, 100), (reserved, 101, 16), (WINDOWS, 117, c), (recovery, end, 1023)]);
        let room = room(&table, PAYLOAD).unwrap();
        assert_eq!(room.esp, Some(0));
        assert_eq!((room.new_esp, room.least), (0, 6 * GIB));
        assert_eq!(room.region, Span { first: 150 * GIB / SECTOR, last: end * MIB / SECTOR - 1 });
        assert_eq!(room.most, (end - 150 * 1024) * MIB);
        // All of it.
        let plan = room.plan(u64::MAX);
        assert_eq!(plan.esp, Esp::Existing(0));
        let bytes = |s: Span| s.sectors() * SECTOR;
        assert_eq!(plan.system.first, room.region.first);
        assert_eq!(bytes(plan.system), 2 * GIB);
        assert_eq!(plan.home.first, plan.system.last + 1);
        let models = plan.models.unwrap();
        assert_eq!(models.first, plan.home.last + 1);
        assert_eq!(models.last, room.region.last);
        assert_eq!(bytes(plan.home) + bytes(models), room.most - 2 * GIB);
        // As little as Veda takes, at the start of the space.
        let small = room.plan(0);
        assert_eq!((bytes(small.system), bytes(small.home), small.models), (2 * GIB, 4 * GIB, None));
        assert_eq!(small.system.first, room.region.first);
        // The table takes them, and nothing of what was there has moved.
        let mut changed = table.clone();
        plan.apply(&mut changed, &guids()).unwrap();
        assert_eq!(changed.partitions()[..4], table.partitions()[..]);
        let added: Vec<_> =
            changed.partitions()[4..].iter().map(|p| (Kind::of(&p.type_guid), p.name.clone())).collect();
        assert_eq!(
            added,
            [
                (Kind::VedaSystem, "Veda".into()),
                (Kind::VedaHome, "Veda home".into()),
                (Kind::VedaModels, "Veda models".into())
            ]
        );
        assert_eq!(changed.free(ALIGN / SECTOR), []);
        assert_eq!(present(&changed), Some(Present { esp: Some(0), system: 4, home: 5, models: Some(6) }));
        // Where Veda is, it is not installed again beside itself.
        assert_eq!(super::room(&changed, PAYLOAD), Err(PlanError::VedaPresent));
    }

    #[test]
    fn a_disk_without_an_efi_system_partition_gets_one() {
        // A second disk, with a data partition of 10 GiB.
        let table = disk(100, &[(WINDOWS, 1, 10 * 1024)]);
        let room = room(&table, PAYLOAD).unwrap();
        assert_eq!((room.esp, room.new_esp), (None, GIB));
        let plan = room.plan(room.most);
        let Esp::New(esp) = plan.esp else { panic!("no new EFI system partition") };
        assert_eq!(esp.first, room.region.first);
        assert_eq!(esp.sectors() * SECTOR, GIB);
        assert_eq!(plan.system.first, esp.last + 1);
        let mut changed = table.clone();
        plan.apply(&mut changed, &guids()).unwrap();
        assert_eq!(present(&changed).unwrap().esp, Some(1));
    }

    #[test]
    fn too_little_free_space_is_said_with_how_much_there_is() {
        // 5 GiB free at the end of a disk of 32.
        let table = disk(32, &[(kinds::EFI_SYSTEM, 1, 512), (WINDOWS, 513, 27 * 1024 - 513)]);
        let Err(PlanError::NoRoom { largest, needed }) = room(&table, PAYLOAD) else { panic!("room found") };
        assert_eq!(needed, 6 * GIB);
        // To the megabyte before the backup table.
        assert_eq!(largest, 5 * GIB - MIB);
        // Without an EFI system partition, one more is needed.
        let table = disk(32, &[(WINDOWS, 1, 26 * 1024)]);
        assert_eq!(
            room(&table, PAYLOAD),
            Err(PlanError::NoRoom { largest: 6 * GIB - 2 * MIB, needed: 6 * GIB + 512 * MIB })
        );
        // A table with two entries left.
        let mut full = disk(64, &[(kinds::EFI_SYSTEM, 1, 512)]);
        for i in 0..125u64 {
            let guid = Guid::random([0x80 + i as u8; 16]);
            let span = Span { first: (600 + i) * MIB / SECTOR, last: (601 + i) * MIB / SECTOR - 1 };
            full.add(&NewPartition { type_guid: WINDOWS, guid, span, name: "" }).unwrap();
        }
        assert_eq!(room(&full, PAYLOAD), Err(PlanError::TableFull));
    }

    #[test]
    fn a_whole_disk_is_an_efi_system_partition_and_veda() {
        let sectors = 256 * GIB / SECTOR;
        let (mut table, plan) = whole_disk(512, sectors, PAYLOAD, Guid::random([5; 16])).unwrap();
        let Esp::New(esp) = plan.esp else { panic!("no new EFI system partition") };
        assert_eq!((esp.first, esp.sectors() * SECTOR), (MIB / SECTOR, GIB));
        plan.apply(&mut table, &guids()).unwrap();
        let kinds: Vec<_> = table.partitions().iter().map(|p| Kind::of(&p.type_guid)).collect();
        assert_eq!(kinds, [Kind::EfiSystem, Kind::VedaSystem, Kind::VedaHome, Kind::VedaModels]);
        assert_eq!(table.free(ALIGN / SECTOR), []);
        // A small disk has a smaller one, and a home alone.
        let (_, plan) = whole_disk(512, 16 * GIB / SECTOR, PAYLOAD, Guid::random([5; 16])).unwrap();
        let Esp::New(esp) = plan.esp else { panic!("no new EFI system partition") };
        assert_eq!(esp.sectors() * SECTOR, 512 * MIB);
        assert_eq!(plan.models, None);
        // One too small has nothing.
        assert!(matches!(
            whole_disk(512, 6 * GIB / SECTOR, PAYLOAD, Guid::random([5; 16])),
            Err(PlanError::NoRoom { .. })
        ));
        // Sectors of 4096 bytes: the same places, in their sectors.
        let (_, plan) = whole_disk(4096, 256 * GIB / 4096, PAYLOAD, Guid::random([5; 16])).unwrap();
        let Esp::New(esp) = plan.esp else { panic!("no new EFI system partition") };
        assert_eq!((esp.first, esp.sectors() * 4096), (MIB / 4096, GIB));
        assert_eq!(plan.system.sectors() * 4096, 2 * GIB);
    }

    #[test]
    fn a_veda_that_lacks_its_system_or_its_home_is_not_one_to_write_over() {
        let whole =
            disk(64, &[(kinds::EFI_SYSTEM, 1, 512), (kinds::VEDA_SYSTEM, 513, 2048), (kinds::VEDA_HOME, 2561, 4096)]);
        assert_eq!(present(&whole), Some(Present { esp: Some(0), system: 1, home: 2, models: None }));
        let no_home = disk(64, &[(kinds::EFI_SYSTEM, 1, 512), (kinds::VEDA_SYSTEM, 513, 2048)]);
        assert_eq!(present(&no_home), None);
        // Nor is Veda installed beside the half of one.
        assert_eq!(room(&no_home, PAYLOAD), Err(PlanError::VedaPresent));
        assert_eq!(present(&disk(64, &[(kinds::EFI_SYSTEM, 1, 512)])), None);
        assert_eq!(system_least(PAYLOAD), 728 * MIB);
    }
}
