// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! GUID partition tables (UEFI 2.10, section 5.3): read, checked, and
//! changed.
//!
//! A disk has the table twice: a header in its second sector with the
//! entries after it, and a backup header in its last sector with the
//! entries before it, each with a checksum over itself and one over its
//! entries. Its first sector is an MBR whose one partition covers the disk
//! (the protective MBR), so that a system that knows nothing of the table
//! sees a disk in use.
//!
//! **Reading.** A running system looks for its partitions with
//! [`Table::open`], which takes the main copy if it is whole and the
//! backup otherwise, as the specification has it and as every system
//! does. An installation changes the table, and opens it with
//! [`Table::open_to_change`], which takes nothing on trust: the copy every
//! system goes by whole, the backup's place at the end of the disk, a
//! protective MBR that lists nothing else, the revision and sizes this
//! code writes, and partitions that neither overlap nor leave the space
//! the table gives them. A table that fails any of that is refused with
//! the reason, for the tools of the system that made it to repair: Veda
//! does not guess what another system meant.
//!
//! The one thing it does not ask is that the *other* copy be whole and the
//! same: a write of the table that the power cut short leaves exactly one
//! copy that is ([`Table::stale`] says which is not). Every system reads
//! such a disk by the whole copy, firmware writes the other again from it
//! when the computer starts, and so does the next [`Table::write`].
//!
//! **Changing.** [`Table::write`] writes one copy and then the other,
//! entries before their header, each copy made durable before the next is
//! touched: the backup first and the main copy last, or the main copy
//! first where it was the one not whole. So the copy that systems go by is
//! never the one being written while the other is not whole, and whenever
//! the power goes one whole table is there, the old or the new. Until the
//! main header is written the disk reads as it did before; from then on
//! as it does after. What an installation puts in its new partitions it
//! writes before the table names them.
//!
//! A write the disk refuses part way leaves the same: one whole copy, and
//! which one depends on how far the write got. [`Table::put_back`] writes
//! the table that was there again from that, the copy that is not whole
//! first, so that the whole one stays until the other is.
//!
//! An entry's bytes this code does not set (its attributes, and what a
//! table of longer entries keeps after the name) stay as they were.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::{DiskError, Guid, Sectors, Span};

const SIGNATURE: [u8; 8] = *b"EFI PART";
/// Revision 1.0, the only one there is.
const REVISION: u32 = 0x0001_0000;
/// The bytes of a header of that revision.
const HEADER_BYTES: usize = 92;
/// The bytes of an entry, and how many a new table has: what every system
/// writes.
const ENTRY_BYTES: u32 = 128;
const ENTRIES: u32 = 128;
/// The most bytes of entries a table read here may have (8192 entries of
/// 128 bytes): a header that asks for more is not believed.
const MAX_ENTRY_BYTES: u64 = 1 << 20;
/// The UTF-16 code units of a partition's name.
const NAME_UNITS: usize = 36;
/// The sector sizes disks have.
const SECTOR_SIZES: core::ops::RangeInclusive<u32> = 512..=4096;

/// Why a table was not read or changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GptError {
    Disk(DiskError),
    /// The disk has no GUID partition table.
    Absent,
    /// It has one that is not whole or not consistent: what is wrong.
    Damaged(&'static str),
    /// It has one this code does not change: why.
    Unsupported(&'static str),
    /// Every entry of the table is taken.
    Full,
    /// A partition to add shares sectors with another, lies outside the
    /// space the table gives partitions, or has a GUID one already has.
    Placement,
}

impl fmt::Display for GptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GptError::Disk(e) => write!(f, "{e}"),
            GptError::Absent => f.write_str("the disk has no GUID partition table"),
            GptError::Damaged(what) => write!(f, "the disk's partition table is damaged: {what}"),
            GptError::Unsupported(why) => write!(f, "the disk's partition table cannot be changed: {why}"),
            GptError::Full => f.write_str("the disk's partition table has no room for another partition"),
            GptError::Placement => f.write_str("the partition does not fit where it was to go"),
        }
    }
}

impl From<DiskError> for GptError {
    fn from(e: DiskError) -> GptError {
        GptError::Disk(e)
    }
}

/// What the first sector of a disk says of its partitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mbr {
    /// Nothing: no MBR, or one without partitions.
    None,
    /// One partition of the type that stands for a GUID partition table.
    Protective,
    /// That, and partitions of its own beside it (a hybrid MBR, as Boot
    /// Camp makes): two tables that must agree.
    Hybrid,
    /// Partitions of its own, as the disks of PCs started by a BIOS have.
    Legacy,
}

impl Mbr {
    /// What `sector`, a disk's first, says.
    pub fn of(sector: &[u8]) -> Mbr {
        if sector.len() < 512 || sector[510..512] != [0x55, 0xAA] {
            return Mbr::None;
        }
        let types = sector[446..510].as_chunks::<16>().0.iter().map(|entry| entry[4]);
        let (mut gpt, mut own) = (false, false);
        for t in types {
            match t {
                0x00 => {}
                0xEE => gpt = true,
                _ => own = true,
            }
        }
        match (gpt, own) {
            (false, false) => Mbr::None,
            (true, false) => Mbr::Protective,
            (true, true) => Mbr::Hybrid,
            (false, true) => Mbr::Legacy,
        }
    }

    /// What the first sector of `disk` says.
    pub fn read(disk: &mut impl Sectors) -> Result<Mbr, DiskError> {
        let mut sector = vec![0; disk.sector_size() as usize];
        disk.read(0, &mut sector)?;
        Ok(Mbr::of(&sector))
    }
}

/// The protective MBR of a disk of `sectors` sectors of `sector_size`
/// bytes: its first sector.
pub fn protective_mbr(sector_size: u32, sectors: u64) -> Vec<u8> {
    let mut mbr = vec![0u8; sector_size as usize];
    let entry = &mut mbr[446..462];
    // From the second sector to the end of the disk, or as far as an MBR
    // can say; the addresses in cylinders, heads and sectors likewise.
    entry[1..4].copy_from_slice(&[0x00, 0x02, 0x00]);
    entry[4] = 0xEE;
    entry[5..8].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
    entry[8..12].copy_from_slice(&1u32.to_le_bytes());
    entry[12..16].copy_from_slice(&u32::try_from(sectors - 1).unwrap_or(u32::MAX).to_le_bytes());
    mbr[510..512].copy_from_slice(&[0x55, 0xAA]);
    mbr
}

/// A header, as one copy of the table has it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Header {
    revision: u32,
    size: u32,
    /// Where it is, and where the other copy's is.
    own_lba: u64,
    other_lba: u64,
    first_usable: u64,
    last_usable: u64,
    disk_guid: Guid,
    entries_lba: u64,
    entry_count: u32,
    entry_size: u32,
    entries_crc: u32,
}

/// What a sector that may hold a header holds.
enum Found {
    /// No header: not its signature.
    Nothing,
    /// A header that is not whole: what is wrong with it.
    Bad(&'static str),
    Good(Header),
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3], b[at + 4], b[at + 5], b[at + 6], b[at + 7]])
}

fn guid_at(b: &[u8], at: usize) -> Guid {
    let mut g = [0; 16];
    g.copy_from_slice(&b[at..at + 16]);
    Guid(g)
}

impl Header {
    /// The header in `sector`, which is sector `lba` of its disk.
    fn parse(sector: &[u8], lba: u64) -> Found {
        if sector.len() < HEADER_BYTES || sector[..8] != SIGNATURE {
            return Found::Nothing;
        }
        let size = u32_at(sector, 12);
        if (size as usize) < HEADER_BYTES || size as usize > sector.len() {
            return Found::Bad("a header's size is wrong");
        }
        let mut summed = sector[..size as usize].to_vec();
        summed[16..20].fill(0);
        if crc32fast::hash(&summed) != u32_at(sector, 16) {
            return Found::Bad("a header's checksum is wrong");
        }
        let header = Header {
            revision: u32_at(sector, 8),
            size,
            own_lba: u64_at(sector, 24),
            other_lba: u64_at(sector, 32),
            first_usable: u64_at(sector, 40),
            last_usable: u64_at(sector, 48),
            disk_guid: guid_at(sector, 56),
            entries_lba: u64_at(sector, 72),
            entry_count: u32_at(sector, 80),
            entry_size: u32_at(sector, 84),
            entries_crc: u32_at(sector, 88),
        };
        if header.own_lba != lba {
            return Found::Bad("a header is not where it says it is");
        }
        Found::Good(header)
    }

    /// The header at sector `lba` of `disk`.
    fn read(disk: &mut impl Sectors, lba: u64) -> Result<Found, DiskError> {
        let mut sector = vec![0; disk.sector_size() as usize];
        disk.read(lba, &mut sector)?;
        Ok(Header::parse(&sector, lba))
    }

    /// Its sector, of `sector_size` bytes.
    fn sector(&self, sector_size: u32) -> Vec<u8> {
        let mut s = vec![0u8; sector_size as usize];
        s[..8].copy_from_slice(&SIGNATURE);
        s[8..12].copy_from_slice(&self.revision.to_le_bytes());
        s[12..16].copy_from_slice(&self.size.to_le_bytes());
        s[24..32].copy_from_slice(&self.own_lba.to_le_bytes());
        s[32..40].copy_from_slice(&self.other_lba.to_le_bytes());
        s[40..48].copy_from_slice(&self.first_usable.to_le_bytes());
        s[48..56].copy_from_slice(&self.last_usable.to_le_bytes());
        s[56..72].copy_from_slice(&self.disk_guid.0);
        s[72..80].copy_from_slice(&self.entries_lba.to_le_bytes());
        s[80..84].copy_from_slice(&self.entry_count.to_le_bytes());
        s[84..88].copy_from_slice(&self.entry_size.to_le_bytes());
        s[88..92].copy_from_slice(&self.entries_crc.to_le_bytes());
        let crc = crc32fast::hash(&s[..self.size as usize]);
        s[16..20].copy_from_slice(&crc.to_le_bytes());
        s
    }

    /// The bytes its entries take, if a table may have that many.
    fn entry_bytes(&self) -> Result<usize, &'static str> {
        if self.entry_size < ENTRY_BYTES || !self.entry_size.is_power_of_two() {
            return Err("its entries' size is wrong");
        }
        let bytes = self.entry_count as u64 * self.entry_size as u64;
        if bytes == 0 || bytes > MAX_ENTRY_BYTES {
            return Err("it has more entries than a table has");
        }
        Ok(bytes as usize)
    }

    /// Its entries, read from `disk` and checked against its checksum:
    /// the sectors they take, and their bytes.
    fn entries(&self, disk: &mut impl Sectors) -> Result<Result<(u64, Vec<u8>), &'static str>, DiskError> {
        let bytes = match self.entry_bytes() {
            Ok(bytes) => bytes,
            Err(e) => return Ok(Err(e)),
        };
        let sector_size = disk.sector_size() as usize;
        let sectors = bytes.div_ceil(sector_size) as u64;
        if self.entries_lba.checked_add(sectors).is_none_or(|end| end > disk.sectors()) {
            return Ok(Err("its entries are not on the disk"));
        }
        let mut entries = vec![0; sectors as usize * sector_size];
        // A request at a time of what a disk's driver takes.
        for (i, chunk) in entries.chunks_mut(TRANSFER / sector_size * sector_size).enumerate() {
            disk.read(self.entries_lba + (i * (TRANSFER / sector_size)) as u64, chunk)?;
        }
        entries.truncate(bytes);
        if crc32fast::hash(&entries) != self.entries_crc {
            return Ok(Err("its entries' checksum is wrong"));
        }
        Ok(Ok((sectors, entries)))
    }
}

/// The most bytes of one read or write of the table: what a disk's driver
/// takes at once (`proto::block::MAX_TRANSFER`).
const TRANSFER: usize = 32 * 1024;

/// A partition of a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partition {
    /// Which entry of the table it is, from 0: one less than the number
    /// other systems give it (`nvme0n1p1` is entry 0).
    pub index: usize,
    /// What it is for ([`crate::kinds`]).
    pub type_guid: Guid,
    /// Its own GUID, which no other partition has.
    pub guid: Guid,
    pub span: Span,
    pub attributes: u64,
    pub name: String,
}

/// A partition to add to a table.
#[derive(Debug, Clone, Copy)]
pub struct NewPartition<'a> {
    pub type_guid: Guid,
    pub guid: Guid,
    pub span: Span,
    /// Its name, of which the table keeps the first 36 characters.
    pub name: &'a str,
}

/// A disk's partition table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    sector_size: u32,
    sectors: u64,
    disk_guid: Guid,
    /// The sectors partitions may be in.
    usable: Span,
    entry_size: u32,
    entry_count: u32,
    /// The entries as the disk has them.
    entries: Vec<u8>,
    /// Where the main copy's entries are, and the backup's header and
    /// entries.
    entries_lba: u64,
    backup_lba: u64,
    backup_entries_lba: u64,
    /// Whether it may be written: it was opened to change, or it is new.
    whole: bool,
    /// The copy that was not whole, or not the same as the one read.
    stale: Option<Copy>,
}

/// One of a table's two copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copy {
    /// The header in the disk's second sector, and the entries after it.
    Main,
    /// The header in the disk's last sector, and the entries before it.
    Backup,
}

impl Table {
    /// The table of `disk`, for a system that looks for its partitions:
    /// the main copy, or the backup if the main one is not whole.
    pub fn open(disk: &mut impl Sectors) -> Result<Table, GptError> {
        check_disk(disk)?;
        let last = disk.sectors() - 1;
        let mut reason = None;
        // A copy the disk does not give is passed over as a damaged one
        // is, for the other: the second copy is there for the sectors that
        // go bad as much as for the ones written wrong. Only with no whole
        // copy is the disk's fault what is told.
        let mut unread = None;
        for lba in [1, last] {
            let found = match Header::read(disk, lba) {
                Ok(found) => found,
                Err(e) => {
                    unread = unread.or(Some(e));
                    continue;
                }
            };
            match found {
                Found::Nothing => {}
                Found::Bad(why) => reason = reason.or(Some(why)),
                Found::Good(header) => match header.entries(disk) {
                    Err(e) => unread = unread.or(Some(e)),
                    Ok(Err(why)) => reason = reason.or(Some(why)),
                    Ok(Ok((_, entries))) => {
                        let table = Table {
                            sector_size: disk.sector_size(),
                            sectors: disk.sectors(),
                            disk_guid: header.disk_guid,
                            usable: Span { first: header.first_usable, last: header.last_usable },
                            entry_size: header.entry_size,
                            entry_count: header.entry_count,
                            entries,
                            entries_lba: header.entries_lba,
                            backup_lba: header.other_lba,
                            backup_entries_lba: 0,
                            whole: false,
                            stale: None,
                        };
                        match table.check_partitions() {
                            Ok(()) => return Ok(table),
                            Err(why) => reason = reason.or(Some(why)),
                        }
                    }
                },
            }
        }
        Err(match unread {
            Some(e) => GptError::Disk(e),
            None => reason.map_or(GptError::Absent, GptError::Damaged),
        })
    }

    /// The table of `disk`, for an installation that is to change it: see
    /// the module's documentation for all it has to be.
    pub fn open_to_change(disk: &mut impl Sectors) -> Result<Table, GptError> {
        check_disk(disk)?;
        let last = disk.sectors() - 1;
        let mbr = Mbr::read(disk)?;
        let (primary, backup) = (Header::read(disk, 1)?, Header::read(disk, last)?);
        if matches!((&primary, &backup), (Found::Nothing, Found::Nothing)) {
            return Err(GptError::Absent);
        }
        match mbr {
            Mbr::Protective => {}
            Mbr::Hybrid => return Err(GptError::Unsupported("the disk has a second partition table (a hybrid MBR)")),
            Mbr::None | Mbr::Legacy => return Err(GptError::Damaged("the disk's first sector does not protect it")),
        }
        // A copy of a kind this code does not write is not written over,
        // whatever the other copy is.
        for header in [&primary, &backup] {
            if let Found::Good(header) = header {
                if header.revision != REVISION || header.size as usize != HEADER_BYTES {
                    return Err(GptError::Unsupported("it is of a newer kind than Veda knows"));
                }
                if header.entry_size != ENTRY_BYTES {
                    return Err(GptError::Unsupported("its entries are of a size Veda does not write"));
                }
            }
        }
        // Each copy by itself: a header, its entries, and both where a
        // table has them.
        let sector_size = disk.sector_size();
        let mut main = match primary {
            Found::Good(header) if header.other_lba != last => {
                return Err(GptError::Damaged("its backup copy is not at the end of the disk"));
            }
            Found::Good(header) => Table::copy(disk, header, Copy::Main)?,
            Found::Bad(_) => Err("its main copy is not whole"),
            Found::Nothing => Err("its main copy is missing"),
        };
        let other = match backup {
            Found::Good(header) if header.other_lba == 1 => Table::copy(disk, header, Copy::Backup)?,
            Found::Good(_) | Found::Bad(_) | Found::Nothing => Err("its backup copy is not whole"),
        };
        // The main copy is what systems go by if it is whole; the backup
        // then has to be the same, or is written again with it.
        if let (Ok(main), Ok(other)) = (&mut main, &other)
            && main.same_as(other)
        {
            main.backup_entries_lba = other.backup_entries_lba;
            main.stale = None;
        }
        let table = match (main, other) {
            (Ok(main), _) => main,
            (Err(_), Ok(other)) => other,
            (Err(why), Err(_)) => return Err(GptError::Damaged(why)),
        };
        // Both copies' entries apart from the partitions and from each
        // other, wherever the copy that was not read is to be written.
        let entry_sectors = (table.entries.len() as u64).div_ceil(sector_size as u64);
        let laid_out = table.entries_lba >= 2
            && table.entries_lba + entry_sectors <= table.usable.first
            && table.usable.first <= table.usable.last
            && table.usable.last < table.backup_entries_lba
            && table.backup_entries_lba + entry_sectors <= last;
        if !laid_out {
            return Err(GptError::Damaged("its parts are not where a table has them"));
        }
        table.check_partitions().map_err(GptError::Damaged)?;
        Ok(table)
    }

    /// The table that the copy of `header` is, if its entries are whole:
    /// with the other copy taken as stale, and to go where a table has it.
    fn copy(disk: &mut impl Sectors, header: Header, which: Copy) -> Result<Result<Table, &'static str>, GptError> {
        let (sectors, entries) = match header.entries(disk)? {
            Ok(read) => read,
            Err(why) => return Ok(Err(why)),
        };
        let last = disk.sectors() - 1;
        let (entries_lba, backup_entries_lba, stale) = match which {
            Copy::Main => (header.entries_lba, last.saturating_sub(sectors), Copy::Backup),
            Copy::Backup => (2, header.entries_lba, Copy::Main),
        };
        Ok(Ok(Table {
            sector_size: disk.sector_size(),
            sectors: disk.sectors(),
            disk_guid: header.disk_guid,
            usable: Span { first: header.first_usable, last: header.last_usable },
            entry_size: header.entry_size,
            entry_count: header.entry_count,
            entries,
            entries_lba,
            backup_lba: last,
            backup_entries_lba,
            whole: true,
            stale: Some(stale),
        }))
    }

    /// Whether `other`, read from the other copy, is the same table.
    fn same_as(&self, other: &Table) -> bool {
        self.disk_guid == other.disk_guid
            && self.usable == other.usable
            && self.entry_size == other.entry_size
            && self.entry_count == other.entry_count
            && self.entries == other.entries
    }

    /// The copy that was not whole, or was not the same as the one this
    /// table was read from, when it was opened to change: `None` for a
    /// table whose two copies agreed. [`Table::write`] writes both.
    pub fn stale(&self) -> Option<Copy> {
        self.stale
    }

    /// A new, empty table for a disk of `sectors` sectors of `sector_size`
    /// bytes, as every system lays one out: 128 entries after the header,
    /// and the same before the backup header at the end.
    pub fn new(sector_size: u32, sectors: u64, disk_guid: Guid) -> Result<Table, GptError> {
        if !SECTOR_SIZES.contains(&sector_size) || !sector_size.is_power_of_two() {
            return Err(GptError::Unsupported("the disk's sectors are of a size Veda does not know"));
        }
        let entry_sectors = (ENTRIES * ENTRY_BYTES).div_ceil(sector_size) as u64;
        // The MBR, two headers, two sets of entries, and a sector to use.
        if sectors < 3 + 2 * entry_sectors + 1 {
            return Err(GptError::Unsupported("the disk is too small for a partition table"));
        }
        let backup_lba = sectors - 1;
        let backup_entries_lba = backup_lba - entry_sectors;
        Ok(Table {
            sector_size,
            sectors,
            disk_guid,
            usable: Span { first: 2 + entry_sectors, last: backup_entries_lba - 1 },
            entry_size: ENTRY_BYTES,
            entry_count: ENTRIES,
            entries: vec![0; (ENTRIES * ENTRY_BYTES) as usize],
            entries_lba: 2,
            backup_lba,
            backup_entries_lba,
            whole: true,
            stale: None,
        })
    }

    pub fn sector_size(&self) -> u32 {
        self.sector_size
    }

    /// The sectors of the disk the table is of.
    pub fn sectors(&self) -> u64 {
        self.sectors
    }

    pub fn disk_guid(&self) -> Guid {
        self.disk_guid
    }

    /// The sectors partitions may be in.
    pub fn usable(&self) -> Span {
        self.usable
    }

    fn entry(&self, index: usize) -> &[u8] {
        let size = self.entry_size as usize;
        &self.entries[index * size..(index + 1) * size]
    }

    /// Entry `index`, if it holds a partition.
    pub fn partition(&self, index: usize) -> Option<Partition> {
        if index >= self.entry_count as usize {
            return None;
        }
        let e = self.entry(index);
        let type_guid = guid_at(e, 0);
        if type_guid.is_zero() {
            return None;
        }
        let units: Vec<u16> = e[56..56 + NAME_UNITS * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .take_while(|&u| u != 0)
            .collect();
        Some(Partition {
            index,
            type_guid,
            guid: guid_at(e, 16),
            span: Span { first: u64_at(e, 32), last: u64_at(e, 40) },
            attributes: u64_at(e, 48),
            name: String::from_utf16_lossy(&units),
        })
    }

    /// The partitions, in the order of their entries.
    pub fn partitions(&self) -> Vec<Partition> {
        (0..self.entry_count as usize).filter_map(|i| self.partition(i)).collect()
    }

    /// The partitions in the order they are on the disk.
    fn in_disk_order(&self) -> Vec<Partition> {
        let mut partitions = self.partitions();
        partitions.sort_by_key(|p| p.span.first);
        partitions
    }

    /// Whether every partition is within the usable sectors and apart from
    /// the others; else what is wrong.
    fn check_partitions(&self) -> Result<(), &'static str> {
        if self.usable.first > self.usable.last || self.usable.last >= self.sectors {
            return Err("the space it gives partitions is not on the disk");
        }
        let mut end = None;
        for p in self.in_disk_order() {
            if p.span.first > p.span.last || p.span.first < self.usable.first || p.span.last > self.usable.last {
                return Err("a partition is outside the space it gives partitions");
            }
            if end.is_some_and(|end| p.span.first <= end) {
                return Err("two partitions share sectors");
            }
            end = Some(p.span.last);
        }
        Ok(())
    }

    /// The free space between and around the partitions: every stretch
    /// that begins and ends on a multiple of `align` sectors, in the order
    /// they are on the disk.
    pub fn free(&self, align: u64) -> Vec<Span> {
        let align = align.max(1);
        let mut free = Vec::new();
        let mut gap = |first: u64, end: u64| {
            let (first, end) = (first.next_multiple_of(align), end / align * align);
            if first < end {
                free.push(Span { first, last: end - 1 });
            }
        };
        let mut cursor = self.usable.first;
        for p in self.in_disk_order() {
            gap(cursor, p.span.first);
            cursor = p.span.last + 1;
        }
        gap(cursor, self.usable.last + 1);
        free
    }

    /// How many more partitions the table has entries for.
    pub fn free_entries(&self) -> usize {
        (0..self.entry_count as usize).filter(|&i| guid_at(self.entry(i), 0).is_zero()).count()
    }

    /// Adds a partition in the first free entry: which one it took.
    pub fn add(&mut self, new: &NewPartition) -> Result<usize, GptError> {
        let span = new.span;
        let placed = !new.type_guid.is_zero()
            && !new.guid.is_zero()
            && span.first <= span.last
            && span.first >= self.usable.first
            && span.last <= self.usable.last
            && self.partitions().iter().all(|p| !p.span.overlaps(&span) && p.guid != new.guid);
        if !placed {
            return Err(GptError::Placement);
        }
        let index =
            (0..self.entry_count as usize).find(|&i| guid_at(self.entry(i), 0).is_zero()).ok_or(GptError::Full)?;
        let size = self.entry_size as usize;
        let e = &mut self.entries[index * size..(index + 1) * size];
        e.fill(0);
        e[..16].copy_from_slice(&new.type_guid.0);
        e[16..32].copy_from_slice(&new.guid.0);
        e[32..40].copy_from_slice(&span.first.to_le_bytes());
        e[40..48].copy_from_slice(&span.last.to_le_bytes());
        for (unit, out) in new.name.encode_utf16().take(NAME_UNITS).zip(e[56..].as_chunks_mut::<2>().0) {
            *out = unit.to_le_bytes();
        }
        Ok(index)
    }

    /// The headers of the main copy and of the backup.
    fn headers(&self) -> (Header, Header) {
        let primary = Header {
            revision: REVISION,
            size: HEADER_BYTES as u32,
            own_lba: 1,
            other_lba: self.backup_lba,
            first_usable: self.usable.first,
            last_usable: self.usable.last,
            disk_guid: self.disk_guid,
            entries_lba: self.entries_lba,
            entry_count: self.entry_count,
            entry_size: self.entry_size,
            entries_crc: crc32fast::hash(&self.entries),
        };
        let backup =
            Header { own_lba: self.backup_lba, other_lba: 1, entries_lba: self.backup_entries_lba, ..primary.clone() };
        (primary, backup)
    }

    /// Writes the table to `disk`: the backup, then the main copy (the
    /// other way round where the main copy was the one not whole), each
    /// durable before anything else is written (see the module's
    /// documentation). The disk's first sector is not written: a new
    /// disk's is [`protective_mbr`], which its installation writes.
    pub fn write(&self, disk: &mut impl Sectors) -> Result<(), GptError> {
        // Where the backup is the whole one, it stays until the main copy
        // is.
        self.write_from(disk, if self.stale == Some(Copy::Main) { Copy::Main } else { Copy::Backup })
    }

    /// Writes the table to `disk` again after the [`Table::write`] of the
    /// one that was to replace it failed part way. That write left one
    /// copy whole, the backup or the main one by how far it got, and
    /// perhaps the other not: the one that is not whole now is written
    /// first, so that the disk has a whole table whenever the power goes
    /// during this too, and whichever write of it the disk refuses.
    pub fn put_back(&self, disk: &mut impl Sectors) -> Result<(), GptError> {
        let last = disk.sectors().saturating_sub(1);
        let first = match (copy_is_whole(disk, 1), copy_is_whole(disk, last)) {
            (false, true) => Copy::Main,
            _ => Copy::Backup,
        };
        self.write_from(disk, first)
    }

    /// Writes both copies to `disk`, `first` first.
    fn write_from(&self, disk: &mut impl Sectors, first: Copy) -> Result<(), GptError> {
        if !self.whole {
            return Err(GptError::Unsupported("only one of its copies was read"));
        }
        if disk.sector_size() != self.sector_size || disk.sectors() != self.sectors {
            return Err(GptError::Unsupported("it is another disk's"));
        }
        let size = self.sector_size as usize;
        let mut entries = self.entries.clone();
        entries.resize(entries.len().next_multiple_of(size), 0);
        let (primary, backup) = self.headers();
        let mut copies = [(self.backup_entries_lba, backup), (self.entries_lba, primary)];
        if first == Copy::Main {
            copies.reverse();
        }
        for (entries_lba, header) in copies {
            for (i, chunk) in entries.chunks(TRANSFER / size * size).enumerate() {
                disk.write(entries_lba + (i * (TRANSFER / size)) as u64, chunk)?;
            }
            disk.flush()?;
            disk.write(header.own_lba, &header.sector(self.sector_size))?;
            disk.flush()?;
        }
        Ok(())
    }
}

/// Whether the copy of a table whose header is at sector `lba` of `disk`
/// is whole as it is on the disk now: a header with its checksum, where
/// it says it is, and entries with theirs. A copy that cannot be read is
/// not.
fn copy_is_whole(disk: &mut impl Sectors, lba: u64) -> bool {
    match Header::read(disk, lba) {
        Ok(Found::Good(header)) => matches!(header.entries(disk), Ok(Ok(_))),
        Ok(Found::Bad(_) | Found::Nothing) | Err(_) => false,
    }
}

/// Whether `disk` is one a table can be on.
fn check_disk(disk: &impl Sectors) -> Result<(), GptError> {
    let size = disk.sector_size();
    if !SECTOR_SIZES.contains(&size) || !size.is_power_of_two() {
        return Err(GptError::Unsupported("the disk's sectors are of a size Veda does not know"));
    }
    if disk.sectors() < 3 {
        return Err(GptError::Absent);
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/disks/gpt/tests.rs"]
mod tests;
