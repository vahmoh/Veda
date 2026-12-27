// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! FAT file systems, as an installation writes them: the one firmware
//! reads, so the one Veda's system partition and every EFI system
//! partition hold (Microsoft's "FAT32 File System Specification", which
//! the UEFI specification names).
//!
//! An installation does two things with one. It makes a new FAT32 file
//! system with its files ([`make`]): Veda's system partition, and the EFI
//! system partition of a disk that has none. And it puts Veda's loader
//! beside what other systems keep on the EFI system partition that is
//! there, FAT16 or FAT32 ([`add`]). Either is read back afterwards from
//! the disk ([`check`]) and compared byte for byte with what was to be
//! written.
//!
//! **A new file system** is none until it is whole: its first sector,
//! which says that it is one, is written last, after its files.
//!
//! **A file system others use** holds what starts their systems. FAT keeps
//! no journal: a file is an entry in a directory, a chain in the
//! allocation table and its clusters, and a write that the power cuts
//! short between those can leave an entry that points at clusters the
//! table calls free, which the next file written then shares. So [`add`]
//! first walks the whole file system and refuses one that has such faults
//! already, for the system that uses it to repair. Then every change is a
//! series of steps, each made durable before the next, after any of which
//! the file system is sound and every file whole:
//!
//! * a **new file**: its contents, into clusters that are free; then the
//!   allocation table that takes them; then its entry in the directory,
//!   which is in one sector, so that the file is there whole or not at
//!   all. A new directory likewise, and a directory that has to grow;
//! * a file **in place of another**: the new contents and their clusters
//!   as above; then the entry, in its one sector, changed to point at
//!   them; and only then the allocation table that frees the old ones. The
//!   name is never without a file, the old one or the new one;
//! * a file that already holds what it is to hold is not written at all.
//!
//! All that a cut can leave is clusters that are taken and unused, which
//! any system's check gives back. Of both allocation tables the first is
//! written first, as every system reads the first; a cluster is taken for
//! a file only if both call it free. The file system's first sector is
//! never written, nor is anything this code did not make.
//!
//! FAT12, which only partitions of a few megabytes have, is not written
//! to: its table's cells cross sectors.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use disks::{DiskError, Sectors, Span};

#[cfg(test)]
#[path = "../../../../verification/unit/services/installer/fat/tests.rs"]
pub(crate) mod tests;

/// Why a file system was not written, or not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FatError {
    /// The disk failed.
    Disk(String),
    /// The partition does not hold a FAT file system this code can use.
    NotFat(String),
    /// The file system is one, and has faults that its own system's tools
    /// repair.
    Faulty(String),
    /// The file system has too little room: bytes needed, and free.
    Full { needed: u64, free: u64 },
    /// The caller asked to stop.
    Stopped,
    /// The file of this path does not read back as it was written.
    Differs(String),
}

impl fmt::Display for FatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FatError::Disk(why) => write!(f, "the disk did not take the files ({why})"),
            FatError::NotFat(why) => write!(f, "the partition's file system cannot be used ({why})"),
            FatError::Faulty(why) => write!(f, "the partition's file system has faults ({why})"),
            FatError::Full { needed, free } => {
                write!(f, "the partition has {} KiB free, and {} KiB are needed", free / 1024, needed / 1024)
            }
            FatError::Stopped => f.write_str("stopped"),
            FatError::Differs(path) => write!(f, "{path} does not read back as it was written"),
        }
    }
}

impl From<DiskError> for FatError {
    fn from(e: DiskError) -> FatError {
        FatError::Disk(e.to_string())
    }
}

fn not_fat(why: &str) -> FatError {
    FatError::NotFat(why.into())
}

fn faulty(why: &str) -> FatError {
    FatError::Faulty(why.into())
}

/// A file to write: its path from the file system's root, with `/`
/// between its parts, and what it holds.
#[derive(Debug, Clone, Copy)]
pub struct Item<'a> {
    pub path: &'a str,
    pub data: &'a [u8],
}

/// The most bytes read or written at once: what a disk's driver takes
/// (`proto::block::MAX_TRANSFER`).
const TRANSFER: usize = 32 * 1024;
/// The most bytes of an allocation table held in memory: the table of
/// four million clusters, more than an EFI system partition's or a system
/// partition's.
const MOST_TABLE: u64 = 16 << 20;
/// The most bytes of a directory: the 65 536 entries FAT allows one.
const MOST_FOLDER: usize = 65_536 * SLOT;
/// The deepest directories are followed.
const DEEPEST: usize = 64;
/// The largest file that is compared with what is to replace it.
const MOST_COMPARED: usize = 32 << 20;

/// The bytes of a directory's entry.
const SLOT: usize = 32;
const LABEL: u8 = 0x08;
const DIRECTORY: u8 = 0x10;
const ARCHIVE: u8 = 0x20;
/// The attributes of an entry that is part of a long name.
const LONG: u8 = 0x0F;
/// The first byte of an entry that is free, and of the entry after a
/// directory's last.
const FREED: u8 = 0xE5;
const LAST: u8 = 0x00;

/// The sector a new file system keeps a copy of its first in.
const BACKUP: u16 = 6;
/// What marks the sector of the free count: at its start, before the
/// count and at its end.
const INFO_LEAD: u32 = 0x4161_5252;
const INFO_BODY: u32 = 0x6141_7272;
const INFO_TAIL: u32 = 0xAA55_0000;

/// The date and time the files are stamped with: seconds since 1970.
static NOW: AtomicU64 = AtomicU64::new(0);

/// Sets the date and time files are stamped with from here on (`seconds`
/// since 1970, in UTC).
pub fn set_time(seconds: u64) {
    NOW.store(seconds, Ordering::Relaxed);
}

/// The year, month, day, hour, minute and second of `seconds` since 1970,
/// within what FAT can say: 1980 to 2107.
fn calendar(seconds: u64) -> [u16; 6] {
    const FIRST: u64 = 315_532_800; // 1980-01-01
    const LATEST: u64 = 4_354_819_199; // 2107-12-31 23:59:59
    let seconds = seconds.clamp(FIRST, LATEST);
    let (days, of_day) = (seconds / 86_400, seconds % 86_400);
    // Days to a date of the Gregorian calendar (Howard Hinnant's
    // `civil_from_days`), for days after 1970.
    let z = days + 719_468;
    let (era, day_of_era) = (z / 146_097, z % 146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    [year, month, day, of_day / 3600, of_day / 60 % 60, of_day % 60].map(|n| n as u16)
}

/// A date and a time as a directory's entry has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    date: u16,
    time: u16,
}

impl Stamp {
    fn now() -> Stamp {
        let [year, month, day, hour, minute, second] = calendar(NOW.load(Ordering::Relaxed));
        Stamp { date: ((year - 1980) << 9) | (month << 5) | day, time: (hour << 11) | (minute << 5) | (second / 2) }
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

fn long(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// How wide the cells of an allocation table are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Width {
    Sixteen,
    ThirtyTwo,
}

/// Where a file system's first directory is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Root {
    /// FAT16: a place of its own before the clusters, `bytes` long.
    Fixed { at: u64, bytes: u64 },
    /// FAT32: a chain of clusters as any directory's, from this one.
    Chain(u32),
}

/// What a file system's first sector says of it. Places are in bytes from
/// the partition's first.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Geometry {
    /// The bytes of a sector as the file system counts them, and how many
    /// it has.
    sector: u64,
    total: u64,
    /// The sectors before the allocation tables.
    reserved: u64,
    /// The allocation tables: where the first is, the bytes of each, and
    /// how many there are.
    tables: u64,
    table_bytes: u64,
    copies: u64,
    root: Root,
    /// Where the clusters are, the bytes of each, and how many there are.
    data: u64,
    cluster: u64,
    clusters: u32,
    width: Width,
    /// FAT32: where the sector that keeps the count of free clusters is.
    info: Option<u64>,
    /// The file system's number.
    id: u32,
}

impl Geometry {
    /// Reads `first`, the 512 first bytes of a partition of `bytes` bytes
    /// on a disk of sectors of `unit` bytes.
    fn parse(first: &[u8], unit: u64, bytes: u64) -> Result<Geometry, FatError> {
        if first[510] != 0x55 || first[511] != 0xAA {
            return Err(not_fat("its first sector is not a file system's"));
        }
        let sector = u64::from(word(first, 11));
        let (per_cluster, reserved, copies) = (u64::from(first[13]), u64::from(word(first, 14)), u64::from(first[16]));
        let root_entries = u64::from(word(first, 17));
        let total = if word(first, 19) != 0 { u64::from(word(first, 19)) } else { u64::from(long(first, 32)) };
        let small_table = u64::from(word(first, 22));
        let per_table = if small_table != 0 { small_table } else { u64::from(long(first, 36)) };
        let sane = sector.is_power_of_two()
            && (512..=4096).contains(&sector)
            && sector.is_multiple_of(unit)
            && per_cluster.is_power_of_two()
            && reserved >= 1
            && (1..=2).contains(&copies)
            && per_table >= 1;
        if !sane {
            return Err(not_fat("its first sector is not a FAT file system's"));
        }
        let root_sectors = (root_entries * SLOT as u64).div_ceil(sector);
        let data_sector = reserved + copies * per_table + root_sectors;
        if data_sector >= total || total * sector > bytes {
            return Err(not_fat("it does not fit its partition"));
        }
        let clusters = (total - data_sector) / per_cluster;
        let width = match clusters {
            0..4085 => return Err(not_fat("it is FAT12, which Veda does not write to")),
            4085..65_525 => Width::Sixteen,
            65_525..=0x0FFF_FFF5 => Width::ThirtyTwo,
            _ => return Err(not_fat("it has more clusters than FAT has")),
        };
        let tables = reserved * sector;
        let table_bytes = per_table * sector;
        let (root, info, id) = match width {
            Width::Sixteen => {
                if small_table == 0 || root_entries == 0 {
                    return Err(not_fat("its first sector is not a FAT16 file system's"));
                }
                let root = Root::Fixed { at: tables + copies * table_bytes, bytes: root_sectors * sector };
                (root, None, long(first, 39))
            }
            Width::ThirtyTwo => {
                // A FAT32 of another version, or one that keeps a single
                // table current and leaves the other behind.
                let known = small_table == 0 && root_entries == 0 && word(first, 42) == 0 && first[40] & 0x80 == 0;
                let root = u64::from(long(first, 44));
                if !known || root < 2 || root >= clusters + 2 {
                    return Err(not_fat("its first sector is not a FAT32 file system's that Veda knows"));
                }
                let info = u64::from(word(first, 48));
                let info = (1..reserved).contains(&info).then_some(info * sector);
                (Root::Chain(root as u32), info, long(first, 67))
            }
        };
        let cell = if width == Width::Sixteen { 2 } else { 4 };
        if (clusters + 2) * cell > table_bytes {
            return Err(not_fat("its allocation table is smaller than its clusters need"));
        }
        if table_bytes > MOST_TABLE {
            return Err(not_fat("it is larger than the file systems Veda writes to"));
        }
        Ok(Geometry {
            sector,
            total,
            reserved,
            tables,
            table_bytes,
            copies,
            root,
            data: data_sector * sector,
            cluster: per_cluster * sector,
            clusters: clusters as u32,
            width,
            info,
            id,
        })
    }

    /// A new FAT32 file system for a partition of `sectors` sectors of
    /// `unit` bytes, numbered `id`.
    fn fresh(sectors: u64, unit: u64, id: u32) -> Result<Geometry, FatError> {
        let too_small = || not_fat("the partition is too small for FAT32");
        if !(512..=4096).contains(&unit) || !unit.is_power_of_two() {
            return Err(not_fat("the disk's sectors are of a size FAT does not have"));
        }
        let total = u64::from(u32::try_from(sectors).map_err(|_| not_fat("the partition is too large for FAT32"))?);
        // The clusters Microsoft's own formatting gives a volume of this
        // size, which every system expects of it.
        const SIZES: [(u64, u64); 4] = [(260 << 20, 512), (8 << 30, 4096), (16 << 30, 8192), (32 << 30, 16_384)];
        let cluster = SIZES.iter().find(|(most, _)| total * unit <= *most).map_or(32_768, |&(_, cluster)| cluster);
        let per_cluster = (cluster / unit).max(1);
        // With tables of `per_table` sectors: the sectors before the
        // clusters, which begin on a multiple of their own size (a block
        // of the disk's), and how many clusters there are.
        let layout = |per_table: u64| {
            let before = (32 + 2 * per_table).next_multiple_of(per_cluster);
            Some((before, total.checked_sub(before)? / per_cluster))
        };
        // A table has a cell for every cluster and two more. The fewest
        // sectors that are enough, from as many as would be if every
        // sector were a cluster.
        let cells = |clusters: u64| ((clusters + 2) * 4).div_ceil(unit);
        let enough = |per_table: u64| layout(per_table).is_some_and(|(_, clusters)| cells(clusters) <= per_table);
        let mut per_table = cells(total / per_cluster);
        while per_table > 1 && enough(per_table - 1) {
            per_table -= 1;
        }
        let (before, clusters) = layout(per_table).ok_or_else(too_small)?;
        if clusters < 65_525 {
            return Err(too_small());
        }
        if per_table * unit > MOST_TABLE {
            return Err(not_fat("the partition is too large for the file systems Veda makes"));
        }
        let reserved = before - 2 * per_table;
        Ok(Geometry {
            sector: unit,
            total,
            reserved,
            tables: reserved * unit,
            table_bytes: per_table * unit,
            copies: 2,
            root: Root::Chain(2),
            data: before * unit,
            cluster: per_cluster * unit,
            clusters: clusters as u32,
            width: Width::ThirtyTwo,
            info: Some(unit),
            id,
        })
    }

    /// The first sector of this FAT32 file system, named `label`, in a
    /// partition that begins at the disk's sector `hidden`.
    fn boot_sector(&self, label: &[u8; 11], hidden: u64) -> Vec<u8> {
        let mut s = vec![0u8; self.sector as usize];
        // A jump to code that waits: only firmware of the older kind
        // would run it, and none starts from this partition that way.
        s[..3].copy_from_slice(&[0xEB, 0x58, 0x90]);
        s[0x5A..0x5C].copy_from_slice(&[0xEB, 0xFE]);
        // The name that every system takes for a FAT file system's.
        s[3..11].copy_from_slice(b"MSWIN4.1");
        s[11..13].copy_from_slice(&(self.sector as u16).to_le_bytes());
        s[13] = (self.cluster / self.sector) as u8;
        s[14..16].copy_from_slice(&(self.reserved as u16).to_le_bytes());
        s[16] = self.copies as u8;
        s[21] = 0xF8; // a fixed disk
        s[24..26].copy_from_slice(&63u16.to_le_bytes());
        s[26..28].copy_from_slice(&255u16.to_le_bytes());
        s[28..32].copy_from_slice(&u32::try_from(hidden).unwrap_or(0).to_le_bytes());
        s[32..36].copy_from_slice(&(self.total as u32).to_le_bytes());
        s[36..40].copy_from_slice(&((self.table_bytes / self.sector) as u32).to_le_bytes());
        s[44..48].copy_from_slice(&2u32.to_le_bytes()); // the first directory's cluster
        s[48..50].copy_from_slice(&1u16.to_le_bytes()); // the sector of the free count
        s[50..52].copy_from_slice(&BACKUP.to_le_bytes());
        s[64] = 0x80;
        s[66] = 0x29; // the three fields that follow are there
        s[67..71].copy_from_slice(&self.id.to_le_bytes());
        s[71..82].copy_from_slice(label);
        s[82..90].copy_from_slice(b"FAT32   ");
        s[510..512].copy_from_slice(&[0x55, 0xAA]);
        s
    }

    /// The sector that keeps the count of `free` clusters, and the first
    /// of them (`next`).
    fn info_sector(&self, free: u32, next: u32) -> Vec<u8> {
        let mut s = vec![0u8; self.sector as usize];
        s[..4].copy_from_slice(&INFO_LEAD.to_le_bytes());
        s[484..488].copy_from_slice(&INFO_BODY.to_le_bytes());
        s[488..492].copy_from_slice(&free.to_le_bytes());
        s[492..496].copy_from_slice(&next.to_le_bytes());
        s[508..512].copy_from_slice(&INFO_TAIL.to_le_bytes());
        s
    }

    fn is_wide(&self) -> bool {
        self.width == Width::ThirtyTwo
    }

    /// The bytes of a cell.
    fn cell_bytes(&self) -> usize {
        if self.is_wide() { 4 } else { 2 }
    }

    /// The cell of `cluster` in `table`: 0 for a free cluster.
    fn cell(&self, table: &[u8], cluster: u32) -> u32 {
        let c = cluster as usize;
        if self.is_wide() { long(table, 4 * c) & 0x0FFF_FFFF } else { word(table, 2 * c) }
    }

    /// Sets the cell of `cluster` in `table`.
    fn put(&self, table: &mut [u8], cluster: u32, value: u32) {
        let c = cluster as usize;
        if self.is_wide() {
            // The four bits at the top are not the cell's.
            let kept = long(table, 4 * c) & 0xF000_0000;
            table[4 * c..4 * c + 4].copy_from_slice(&(kept | (value & 0x0FFF_FFFF)).to_le_bytes());
        } else {
            table[2 * c..2 * c + 2].copy_from_slice(&(value as u16).to_le_bytes());
        }
    }

    /// The cell of a chain's last cluster.
    fn end(&self) -> u32 {
        if self.is_wide() { 0x0FFF_FFFF } else { 0xFFFF }
    }

    /// Whether a cell with `value` is a chain's last.
    fn is_end(&self, value: u32) -> bool {
        value >= if self.is_wide() { 0x0FFF_FFF8 } else { 0xFFF8 }
    }

    /// Where `cluster` is.
    fn at(&self, cluster: u32) -> u64 {
        self.data + u64::from(cluster - 2) * self.cluster
    }

    /// The clusters `bytes` bytes of a file take.
    fn clusters_of(&self, bytes: usize) -> usize {
        (bytes as u64).div_ceil(self.cluster) as usize
    }
}

/// A partition: the sectors of a disk that a file system is in, read and
/// written by the byte they start at.
struct Area<'d, D: Sectors> {
    disk: &'d mut D,
    first: u64,
    unit: usize,
    bytes: u64,
}

impl<'d, D: Sectors> Area<'d, D> {
    fn new(disk: &'d mut D, span: Span) -> Result<Area<'d, D>, FatError> {
        let unit = disk.sector_size() as usize;
        if span.first > span.last || span.last >= disk.sectors() || unit < 512 {
            return Err(not_fat("the partition is not on the disk"));
        }
        Ok(Area { disk, first: span.first, unit, bytes: span.sectors() * unit as u64 })
    }

    /// The sector that byte `at` starts, if `length` bytes from there are
    /// whole sectors of the partition.
    fn lba(&self, at: u64, length: usize) -> Result<u64, FatError> {
        let unit = self.unit as u64;
        let whole = at.is_multiple_of(unit) && (length as u64).is_multiple_of(unit);
        match at.checked_add(length as u64) {
            Some(end) if whole && end <= self.bytes => Ok(self.first + at / unit),
            _ => Err(faulty("a part of it is outside its partition")),
        }
    }

    fn read(&mut self, at: u64, buf: &mut [u8]) -> Result<(), FatError> {
        let lba = self.lba(at, buf.len())?;
        for (i, piece) in buf.chunks_mut(TRANSFER).enumerate() {
            self.disk.read(lba + (i * TRANSFER / self.unit) as u64, piece)?;
        }
        Ok(())
    }

    fn write(&mut self, at: u64, data: &[u8]) -> Result<(), FatError> {
        let lba = self.lba(at, data.len())?;
        for (i, piece) in data.chunks(TRANSFER).enumerate() {
            self.disk.write(lba + (i * TRANSFER / self.unit) as u64, piece)?;
        }
        Ok(())
    }

    /// Has the disk make what was written durable.
    fn settle(&mut self) -> Result<(), FatError> {
        Ok(self.disk.flush()?)
    }
}

/// A directory, read: the place of each of its sectors, and their bytes.
struct Folder {
    sectors: Vec<u64>,
    bytes: Vec<u8>,
    /// Its clusters: none for the directory FAT16 keeps apart.
    chain: Vec<u32>,
}

/// A file or directory, as its entry in a directory has it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// Which of the directory's entries it is.
    slot: usize,
    short: [u8; 11],
    long: Option<String>,
    attributes: u8,
    first: u32,
    size: u32,
}

impl Entry {
    fn is_label(&self) -> bool {
        self.attributes & LABEL != 0
    }

    fn is_directory(&self) -> bool {
        self.attributes & DIRECTORY != 0
    }

    /// Whether it is one of the two entries a directory has for itself and
    /// for the directory it is in.
    fn is_dots(&self) -> bool {
        self.short[0] == b'.'
    }

    /// Whether `name` names it, whatever the case of either.
    fn is_named(&self, name: &str) -> bool {
        !self.is_label()
            && (self.long.as_deref().is_some_and(|long| long.eq_ignore_ascii_case(name))
                || short_text(&self.short).eq_ignore_ascii_case(name))
    }
}

/// A short name as text: `NAME.EXT`.
fn short_text(short: &[u8; 11]) -> String {
    let part = |bytes: &[u8]| -> String {
        let end = bytes.iter().rposition(|&b| b != b' ').map_or(0, |i| i + 1);
        bytes[..end].iter().map(|&b| char::from(b)).collect()
    };
    let (base, extension) = (part(&short[..8]), part(&short[8..]));
    if extension.is_empty() { base } else { format!("{base}.{extension}") }
}

/// What a long name's entries carry of its short name.
fn checksum(short: &[u8; 11]) -> u8 {
    short.iter().fold(0u8, |sum, &b| sum.rotate_right(1).wrapping_add(b))
}

/// Where the 13 characters of a long name's entry are.
const LONG_PLACES: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];

/// The files and directories in a directory's `bytes`, and which entry is
/// the first after its last (how many there are, if it is full). The
/// first cluster of each has 32 bits where the table is `wide`.
fn entries(bytes: &[u8], wide: bool) -> (Vec<Entry>, usize) {
    let slots = bytes.len() / SLOT;
    let mut found = Vec::new();
    // The long name being gathered: its characters, the checksum its
    // entries carry, and which of them comes next.
    let mut gathered: Option<(Vec<u16>, u8, u8)> = None;
    for slot in 0..slots {
        let e = &bytes[slot * SLOT..(slot + 1) * SLOT];
        match (e[0], e[11] & 0x3F) {
            (LAST, _) => return (found, slot),
            (FREED, _) => gathered = None,
            (order, LONG) => {
                let number = order & 0x3F;
                if order & 0x40 != 0 && (1..=20).contains(&number) {
                    gathered = Some((vec![0; usize::from(number) * 13], e[13], number));
                }
                gathered = match gathered.take() {
                    Some((mut name, sum, next)) if next == number && next >= 1 && sum == e[13] => {
                        for (i, &at) in LONG_PLACES.iter().enumerate() {
                            name[(usize::from(number) - 1) * 13 + i] = u16::from_le_bytes([e[at], e[at + 1]]);
                        }
                        Some((name, sum, next - 1))
                    }
                    _ => None,
                };
            }
            _ => {
                let mut short = [0u8; 11];
                short.copy_from_slice(&e[..11]);
                let long_name = gathered.take().and_then(|(name, sum, next)| {
                    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                    (next == 0 && sum == checksum(&short)).then(|| String::from_utf16_lossy(&name[..end]))
                });
                let first = word(e, 26) | if wide { word(e, 20) << 16 } else { 0 };
                found.push(Entry { slot, short, long: long_name, attributes: e[11], first, size: long(e, 28) });
            }
        }
    }
    (found, slots)
}

/// An entry of a short name.
fn short_entry(short: &[u8; 11], attributes: u8, first: u32, size: u32, when: Stamp) -> [u8; SLOT] {
    let mut e = [0u8; SLOT];
    e[..11].copy_from_slice(short);
    e[11] = attributes;
    e[14..16].copy_from_slice(&when.time.to_le_bytes()); // made
    e[16..18].copy_from_slice(&when.date.to_le_bytes());
    e[18..20].copy_from_slice(&when.date.to_le_bytes()); // read
    e[20..22].copy_from_slice(&((first >> 16) as u16).to_le_bytes());
    e[22..24].copy_from_slice(&when.time.to_le_bytes()); // written
    e[24..26].copy_from_slice(&when.date.to_le_bytes());
    e[26..28].copy_from_slice(&(first as u16).to_le_bytes());
    e[28..32].copy_from_slice(&size.to_le_bytes());
    e
}

/// The characters of the names this code gives: what every system takes
/// in a name, short or long.
fn nameable(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"-_~".contains(&c)
}

/// The entries of a new file or directory `name`, in a directory whose
/// short names are `taken`: the entries of its long name, if it needs one,
/// and its own after them, which says where it is (`first`) and how long.
fn entries_for(
    name: &str,
    taken: &BTreeSet<[u8; 11]>,
    attributes: u8,
    first: u32,
    size: u32,
    when: Stamp,
) -> Result<Vec<[u8; SLOT]>, FatError> {
    let unnameable = || FatError::NotFat(format!("{name} is not a name Veda gives a file"));
    let (base, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let plain = |part: &str| part.bytes().all(nameable);
    if base.is_empty() || !plain(base) || !plain(extension) || name.len() > 64 {
        return Err(unnameable());
    }
    let pack = |base: &str, extension: &str| {
        let mut short = [b' '; 11];
        for (to, from) in short[..8].iter_mut().zip(base.bytes()) {
            *to = from.to_ascii_uppercase();
        }
        for (to, from) in short[8..].iter_mut().zip(extension.bytes()) {
            *to = from.to_ascii_uppercase();
        }
        short
    };
    let own = |short: &[u8; 11]| short_entry(short, attributes, first, size, when);
    let whole = pack(base, extension);
    if base.len() <= 8 && extension.len() <= 3 && !taken.contains(&whole) {
        if !name.bytes().any(|c| c.is_ascii_lowercase()) {
            // A name of the old kind is its own short name.
            return Ok(vec![own(&whole)]);
        }
        return Ok(with_long_name(name, &whole, own(&whole)));
    }
    // A short name for it that no other entry has: what fits of it, and a
    // number.
    for number in 1..100u32 {
        let tail = format!("~{number}");
        let short = pack(&format!("{}{tail}", &base[..base.len().min(8 - tail.len())]), extension);
        if !taken.contains(&short) {
            return Ok(with_long_name(name, &short, own(&short)));
        }
    }
    Err(unnameable())
}

/// The entries of the long name `name` of the file whose own entry is
/// `own`, of the short name `short`; and `own` after them.
fn with_long_name(name: &str, short: &[u8; 11], own: [u8; SLOT]) -> Vec<[u8; SLOT]> {
    let mut units: Vec<u16> = name.encode_utf16().collect();
    if !units.len().is_multiple_of(13) {
        // The name's end, and then what fills the last entry.
        units.push(0);
        units.resize(units.len().next_multiple_of(13), 0xFFFF);
    }
    let count = units.len() / 13;
    let sum = checksum(short);
    // The last part of the name comes first.
    let mut out: Vec<[u8; SLOT]> = (1..=count)
        .rev()
        .map(|number| {
            let mut e = [0u8; SLOT];
            e[0] = number as u8 | if number == count { 0x40 } else { 0 };
            e[11] = LONG;
            e[13] = sum;
            for (i, &at) in LONG_PLACES.iter().enumerate() {
                e[at..at + 2].copy_from_slice(&units[(number - 1) * 13 + i].to_le_bytes());
            }
            e
        })
        .collect();
    out.push(own);
    out
}

/// Sets where the file or directory of the entry `e` is.
fn point(e: &mut [u8], first: u32) {
    e[20..22].copy_from_slice(&((first >> 16) as u16).to_le_bytes());
    e[26..28].copy_from_slice(&(first as u16).to_le_bytes());
}

/// What takes a piece of a file as it is read: where in the file the
/// piece is, and its bytes.
type Take<'a> = dyn FnMut(usize, &[u8]) -> Result<(), FatError> + 'a;

/// A directory: the file system's first, or the one that begins at a
/// cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Root,
    At(u32),
}

/// A FAT file system in a partition, with its allocation table in memory.
struct Fat<'d, D: Sectors> {
    area: Area<'d, D>,
    g: Geometry,
    /// The first allocation table, as it is to be.
    table: Vec<u8>,
    /// The sectors of it that the disk does not have yet.
    changed: BTreeSet<usize>,
    /// Clusters the first table calls free and the second does not.
    held: BTreeSet<u32>,
    /// No cluster before this one is looked at for a free one.
    hint: u32,
}

impl<'d, D: Sectors> Fat<'d, D> {
    /// The file system in the sectors `span` of `disk`.
    fn open(disk: &'d mut D, span: Span) -> Result<Fat<'d, D>, FatError> {
        let mut area = Area::new(disk, span)?;
        let mut first = vec![0u8; area.unit];
        area.read(0, &mut first)?;
        let g = Geometry::parse(&first, area.unit as u64, area.bytes)?;
        let mut table = vec![0u8; g.table_bytes as usize];
        area.read(g.tables, &mut table)?;
        let mut held = BTreeSet::new();
        if g.copies == 2 {
            let mut second = vec![0u8; g.table_bytes as usize];
            area.read(g.tables + g.table_bytes, &mut second)?;
            if second != table {
                let only_first = |&c: &u32| g.cell(&table, c) == 0 && g.cell(&second, c) != 0;
                held = (2..g.clusters + 2).filter(only_first).collect();
            }
        }
        Ok(Fat { area, g, table, changed: BTreeSet::new(), held, hint: 2 })
    }

    fn cell(&self, cluster: u32) -> u32 {
        self.g.cell(&self.table, cluster)
    }

    fn set_cell(&mut self, cluster: u32, value: u32) {
        self.g.put(&mut self.table, cluster, value);
        self.changed.insert(cluster as usize * self.g.cell_bytes() / self.area.unit);
    }

    fn is_free(&self, cluster: u32) -> bool {
        self.cell(cluster) == 0 && !self.held.contains(&cluster)
    }

    /// The bytes that are free for files.
    fn free(&self) -> u64 {
        (2..self.g.clusters + 2).filter(|&c| self.is_free(c)).count() as u64 * self.g.cluster
    }

    /// The clusters of the chain that begins at `first`; none for a file
    /// that has none (`first` is 0).
    fn chain(&self, first: u32) -> Result<Vec<u32>, FatError> {
        let mut chain = Vec::new();
        if first == 0 {
            return Ok(chain);
        }
        let mut cluster = first;
        loop {
            if cluster < 2 || cluster >= self.g.clusters + 2 {
                return Err(faulty("a file's clusters lead out of the file system"));
            }
            if chain.len() >= self.g.clusters as usize {
                return Err(faulty("a file's clusters lead round in a ring"));
            }
            chain.push(cluster);
            match self.cell(cluster) {
                0 => return Err(faulty("a file's clusters lead into free space")),
                next if self.g.is_end(next) => return Ok(chain),
                next => cluster = next,
            }
        }
    }

    /// Reads the directory at `place`.
    fn folder(&mut self, place: Place) -> Result<Folder, FatError> {
        let unit = self.area.unit as u64;
        let (sectors, chain): (Vec<u64>, Vec<u32>) = match (place, self.g.root) {
            (Place::Root, Root::Fixed { at, bytes }) => {
                ((0..bytes / unit).map(|i| at + i * unit).collect(), Vec::new())
            }
            (Place::Root, Root::Chain(first)) | (Place::At(first), _) => {
                let chain = self.chain(first)?;
                if chain.is_empty() || chain.len() as u64 * self.g.cluster > MOST_FOLDER as u64 {
                    return Err(faulty("a directory is not of a size FAT has them"));
                }
                let per = self.g.cluster / unit;
                let sectors = chain.iter().flat_map(|&c| (0..per).map(move |i| (c, i)));
                (sectors.map(|(c, i)| self.g.at(c) + i * unit).collect(), chain)
            }
        };
        let unit = unit as usize;
        let mut bytes = vec![0u8; sectors.len() * unit];
        // Each run of sectors that follow one another, in one read.
        let mut i = 0;
        while i < sectors.len() {
            let most = (TRANSFER / unit).min(sectors.len() - i);
            let run = (1..most).find(|&n| sectors[i + n] != sectors[i] + (n * unit) as u64).unwrap_or(most);
            self.area.read(sectors[i], &mut bytes[i * unit..(i + run) * unit])?;
            i += run;
        }
        Ok(Folder { sectors, bytes, chain })
    }

    /// The files and directories in `folder`.
    fn list(&self, folder: &Folder) -> Vec<Entry> {
        entries(&folder.bytes, self.g.is_wide()).0
    }

    /// The entry of `name` in `folder`, if it has one.
    fn find(&self, folder: &Folder, name: &str) -> Option<Entry> {
        self.list(folder).into_iter().find(|e| e.is_named(name))
    }

    /// Writes the sector of `folder` that its entry `slot` is in, and has
    /// the disk make it durable.
    fn store(&mut self, folder: &Folder, slot: usize) -> Result<(), FatError> {
        let unit = self.area.unit;
        let sector = slot * SLOT / unit;
        self.area.write(folder.sectors[sector], &folder.bytes[sector * unit..(sector + 1) * unit])?;
        self.area.settle()
    }

    /// Writes the sectors of the allocation table that changed, to the
    /// first table and then to the second, and has the disk make them
    /// durable.
    fn store_table(&mut self) -> Result<(), FatError> {
        let unit = self.area.unit;
        let sectors: Vec<usize> = std::mem::take(&mut self.changed).into_iter().collect();
        if sectors.is_empty() {
            return Ok(());
        }
        for copy in 0..self.g.copies {
            let mut i = 0;
            while i < sectors.len() {
                let most = (TRANSFER / unit).min(sectors.len() - i);
                let run = (1..most).find(|&n| sectors[i + n] != sectors[i] + n).unwrap_or(most);
                let from = sectors[i] * unit;
                let at = self.g.tables + copy * self.g.table_bytes + from as u64;
                self.area.write(at, &self.table[from..from + run * unit])?;
                i += run;
            }
        }
        self.area.settle()
    }

    /// Takes `count` free clusters as one chain, in the table in memory.
    fn allocate(&mut self, count: usize) -> Result<Vec<u32>, FatError> {
        let mut found = Vec::with_capacity(count);
        let mut cluster = self.hint;
        while found.len() < count && cluster < self.g.clusters + 2 {
            if self.is_free(cluster) {
                found.push(cluster);
            }
            cluster += 1;
        }
        if found.len() < count {
            return Err(FatError::Full { needed: count as u64 * self.g.cluster, free: self.free() });
        }
        self.hint = cluster;
        for i in 0..found.len() {
            let next = found.get(i + 1).copied().unwrap_or(self.g.end());
            self.set_cell(found[i], next);
        }
        Ok(found)
    }

    /// How many bytes from byte `at` of a file whose clusters are `chain`
    /// are side by side on the disk, as far as is read or written at once.
    fn run(&self, chain: &[u32], at: usize) -> usize {
        let cluster = self.g.cluster as usize;
        let (index, within) = (at / cluster, at % cluster);
        let mut run = 1;
        while index + run < chain.len()
            && chain[index + run] == chain[index] + run as u32
            && run * cluster - within < TRANSFER
        {
            run += 1;
        }
        (run * cluster - within).min(TRANSFER)
    }

    /// Where byte `at` of a file whose clusters are `chain` is.
    fn place(&self, chain: &[u32], at: usize) -> u64 {
        let cluster = self.g.cluster as usize;
        self.g.at(chain[at / cluster]) + (at % cluster) as u64
    }

    /// Writes `data` to the clusters of `chain`, and zeros after it to the
    /// last cluster's end.
    fn write_data(
        &mut self,
        chain: &[u32],
        data: &[u8],
        done: &mut u64,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), FatError> {
        let total = chain.len() * self.g.cluster as usize;
        let mut filled = Vec::new();
        let mut at = 0;
        while at < total {
            let length = self.run(chain, at);
            let place = self.place(chain, at);
            if at + length <= data.len() {
                self.area.write(place, &data[at..at + length])?;
            } else {
                filled.clear();
                filled.extend_from_slice(&data[at.min(data.len())..]);
                filled.resize(length, 0);
                self.area.write(place, &filled)?;
            }
            at += length;
            if !progress(*done + at.min(data.len()) as u64) {
                return Err(FatError::Stopped);
            }
        }
        *done += data.len() as u64;
        self.area.settle()
    }

    /// Reads the `size` bytes of the file whose clusters are `chain`, a
    /// piece at a time: `take` is given where each piece is in the file.
    fn read_data(&mut self, chain: &[u32], size: usize, take: &mut Take<'_>) -> Result<(), FatError> {
        if size as u64 > chain.len() as u64 * self.g.cluster {
            return Err(faulty("a file is longer than its clusters"));
        }
        let unit = self.area.unit;
        let mut piece = vec![0u8; TRANSFER.max(unit)];
        let mut at = 0;
        while at < size {
            let length = self.run(chain, at).min((size - at).next_multiple_of(unit));
            self.area.read(self.place(chain, at), &mut piece[..length])?;
            take(at, &piece[..length.min(size - at)])?;
            at += length;
        }
        Ok(())
    }

    /// The entry of the file or directory at `path`, if there is one.
    fn lookup(&mut self, path: &str) -> Result<Option<Entry>, FatError> {
        let mut place = Place::Root;
        let mut parts = path.split('/').filter(|p| !p.is_empty()).peekable();
        let mut depth = 0;
        while let Some(part) = parts.next() {
            let folder = self.folder(place)?;
            match self.find(&folder, part) {
                Some(entry) if parts.peek().is_none() => return Ok(Some(entry)),
                Some(entry) if entry.is_directory() && entry.first >= 2 && depth < DEEPEST => {
                    place = Place::At(entry.first);
                    depth += 1;
                }
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    /// Walks every directory, and says whether the file system is sound
    /// enough to be written to: every file's clusters its own, in the file
    /// system, and taken.
    fn audit(&mut self) -> Result<(), FatError> {
        let mut owned = vec![false; self.g.clusters as usize + 2];
        let mut claim = |chain: &[u32]| -> Result<(), FatError> {
            for &cluster in chain {
                if std::mem::replace(&mut owned[cluster as usize], true) {
                    return Err(faulty("two files share clusters"));
                }
            }
            Ok(())
        };
        let mut waiting = vec![(Place::Root, 0usize)];
        let mut walked = 0usize;
        while let Some((place, depth)) = waiting.pop() {
            walked += 1;
            if depth > DEEPEST || walked > 65_536 {
                return Err(faulty("its directories are deeper or more than Veda follows"));
            }
            let folder = self.folder(place)?;
            // A directory's own clusters were claimed with its entry; the
            // first directory has no entry.
            if place == Place::Root {
                claim(&folder.chain)?;
            }
            for entry in self.list(&folder) {
                if entry.is_label() || entry.is_dots() || entry.first == 0 {
                    continue;
                }
                claim(&self.chain(entry.first)?)?;
                if entry.is_directory() {
                    waiting.push((Place::At(entry.first), depth + 1));
                }
            }
        }
        Ok(())
    }

    /// Where the `count` entries of one name go in `folder`: the first
    /// free entries that are side by side in one sector, or nowhere if
    /// the directory has to grow for them; and the entry after its last.
    /// Refused here, before anything is written for the name, if the
    /// directory can take no more.
    fn room(&self, folder: &Folder, count: usize) -> Result<(Option<usize>, usize), FatError> {
        let per = self.area.unit / SLOT;
        let slots = folder.bytes.len() / SLOT;
        if count > per {
            return Err(not_fat("a name is longer than Veda gives a file"));
        }
        let end = (0..slots).find(|&i| folder.bytes[i * SLOT] == LAST).unwrap_or(slots);
        let is_free = |i: usize| i >= end || folder.bytes[i * SLOT] == FREED;
        let start = (0..slots / per).find_map(|sector| {
            let mut run = 0;
            (sector * per..(sector + 1) * per).find_map(|i| {
                run = if is_free(i) { run + 1 } else { 0 };
                (run == count).then(|| i + 1 - count)
            })
        });
        // The entries between the directory's end and the new ones, which
        // become free ones, are in one sector: the one it ends in.
        let between = match start {
            Some(start) if start > end => Some(start - 1),
            None if end < slots => Some(slots - 1),
            _ => None,
        };
        match start {
            _ if between.is_some_and(|last| last / per != end / per) => {
                Err(faulty("a directory does not end where its entries do"))
            }
            None if folder.chain.is_empty() => Err(not_fat("its first directory is full")),
            None if folder.bytes.len() + self.g.cluster as usize > MOST_FOLDER => {
                Err(not_fat("a directory of it is full"))
            }
            start => Ok((start, end)),
        }
    }

    /// Puts `new`, the entries of one file or directory, into `folder`: by
    /// one write of one sector, before which the directory is what it was
    /// and after which it has the new entry whole.
    fn insert(&mut self, mut folder: Folder, new: &[[u8; SLOT]]) -> Result<(), FatError> {
        let per = self.area.unit / SLOT;
        let (count, slots) = (new.len(), folder.bytes.len() / SLOT);
        let (Some(start), end) = self.room(&folder, count)? else { return self.grow(folder, new) };
        for (i, entry) in new.iter().enumerate() {
            folder.bytes[(start + i) * SLOT..(start + i + 1) * SLOT].copy_from_slice(entry);
        }
        let after = start + count;
        if after > end && after < slots && folder.bytes[after * SLOT] != LAST {
            // The new entries are the directory's last, and what follows
            // them, which was beyond its end, is not nothing: it is made
            // so, before the directory reaches it.
            folder.bytes[after * SLOT..(after + 1) * SLOT].fill(0);
            if after / per != start / per {
                self.store(&folder, after)?;
            }
        }
        if start > end {
            // The entries are in the sector after the one the directory
            // ends in. They are written, where nothing reads yet; then
            // the entries between become free ones, and the directory
            // reaches the new.
            self.store(&folder, start)?;
            for i in end..start {
                folder.bytes[i * SLOT] = FREED;
            }
            return self.store(&folder, end);
        }
        self.store(&folder, start)
    }

    /// Puts `new` into a cluster more of `folder`, which has no room for
    /// them.
    fn grow(&mut self, mut folder: Folder, new: &[[u8; SLOT]]) -> Result<(), FatError> {
        let slots = folder.bytes.len() / SLOT;
        let (None, end) = self.room(&folder, new.len())? else {
            return Err(faulty("a directory changed as it was read"));
        };
        let Some(&last) = folder.chain.last() else { return Err(not_fat("its first directory is full")) };
        let cluster = self.allocate(1)?[0];
        let mut bytes = vec![0u8; self.g.cluster as usize];
        for (i, entry) in new.iter().enumerate() {
            bytes[i * SLOT..(i + 1) * SLOT].copy_from_slice(entry);
        }
        // The cluster with the entries, which nothing leads to; that it is
        // taken; then that it is the directory's.
        self.area.write(self.g.at(cluster), &bytes)?;
        self.area.settle()?;
        self.store_table()?;
        self.set_cell(last, cluster);
        self.store_table()?;
        if end < slots {
            // The directory still ends before the new cluster: the entries
            // between, which are in its last sector, become free ones.
            for i in end..slots {
                folder.bytes[i * SLOT] = FREED;
            }
            self.store(&folder, end)?;
        }
        Ok(())
    }

    /// The short names of the files and directories in `folder`.
    fn taken(&self, folder: &Folder) -> BTreeSet<[u8; 11]> {
        self.list(folder).into_iter().filter(|e| !e.is_label()).map(|e| e.short).collect()
    }

    /// Makes the directory `name` in `folder`, which is at `place`, and
    /// says where it is.
    fn make_folder(&mut self, place: Place, folder: Folder, name: &str) -> Result<u32, FatError> {
        let when = Stamp::now();
        let mut new = entries_for(name, &self.taken(&folder), DIRECTORY, 0, 0, when)?;
        self.room(&folder, new.len())?;
        let cluster = self.allocate(1)?[0];
        // Its two entries for itself and for the directory it is in (the
        // first directory is cluster 0 there, on FAT32 too).
        let above = match place {
            Place::Root => 0,
            Place::At(above) => above,
        };
        let mut bytes = vec![0u8; self.g.cluster as usize];
        bytes[..SLOT].copy_from_slice(&short_entry(b".          ", DIRECTORY, cluster, 0, when));
        bytes[SLOT..2 * SLOT].copy_from_slice(&short_entry(b"..         ", DIRECTORY, above, 0, when));
        self.area.write(self.g.at(cluster), &bytes)?;
        self.area.settle()?;
        self.store_table()?;
        if let Some(own) = new.last_mut() {
            point(own, cluster);
        }
        self.insert(folder, &new)?;
        Ok(cluster)
    }

    /// Writes `item`, in place of the file of its path if there is one.
    fn put(&mut self, item: &Item, done: &mut u64, progress: &mut dyn FnMut(u64) -> bool) -> Result<(), FatError> {
        let unusable = |what: &str| FatError::Faulty(format!("{} {what}", item.path));
        let size = u32::try_from(item.data.len()).map_err(|_| unusable("is larger than a file can be"))?;
        let mut parts: Vec<&str> = item.path.split('/').filter(|p| !p.is_empty()).collect();
        let name = parts.pop().ok_or_else(|| unusable("names no file"))?;
        if parts.len() > DEEPEST {
            return Err(unusable("is deeper than Veda follows"));
        }
        let mut place = Place::Root;
        for part in parts {
            let folder = self.folder(place)?;
            place = Place::At(match self.find(&folder, part) {
                Some(entry) if entry.is_directory() && entry.first >= 2 => entry.first,
                Some(_) => return Err(unusable("is in what is not a directory")),
                None => self.make_folder(place, folder, part)?,
            });
        }
        let mut folder = self.folder(place)?;
        let when = Stamp::now();
        let Some(old) = self.find(&folder, name) else {
            // A new file: its contents, its clusters, its entry.
            let mut new = entries_for(name, &self.taken(&folder), ARCHIVE, 0, size, when)?;
            self.room(&folder, new.len())?;
            let chain = self.allocate(self.g.clusters_of(item.data.len()))?;
            self.write_data(&chain, item.data, done, progress)?;
            self.store_table()?;
            if let Some(own) = new.last_mut() {
                point(own, chain.first().copied().unwrap_or(0));
            }
            return self.insert(folder, &new);
        };
        if old.is_directory() {
            return Err(unusable("is a directory"));
        }
        let old_chain = self.chain(old.first)?;
        if self.is_same(&old, &old_chain, item.data)? {
            *done += item.data.len() as u64;
            return if progress(*done) { Ok(()) } else { Err(FatError::Stopped) };
        }
        // In place of a file: the new contents and their clusters; the
        // entry, which is in one sector, to them; the old clusters free.
        let chain = self.allocate(self.g.clusters_of(item.data.len()))?;
        self.write_data(&chain, item.data, done, progress)?;
        self.store_table()?;
        let e = &mut folder.bytes[old.slot * SLOT..(old.slot + 1) * SLOT];
        e[11] |= ARCHIVE;
        e[18..20].copy_from_slice(&when.date.to_le_bytes());
        e[22..24].copy_from_slice(&when.time.to_le_bytes());
        e[24..26].copy_from_slice(&when.date.to_le_bytes());
        e[28..32].copy_from_slice(&size.to_le_bytes());
        point(e, chain.first().copied().unwrap_or(0));
        self.store(&folder, old.slot)?;
        for cluster in old_chain {
            self.set_cell(cluster, 0);
        }
        self.store_table()
    }

    /// Whether the file of `entry`, whose clusters are `chain`, holds
    /// `data` and nothing else.
    fn is_same(&mut self, entry: &Entry, chain: &[u32], data: &[u8]) -> Result<bool, FatError> {
        let comparable = entry.size as usize == data.len()
            && data.len() <= MOST_COMPARED
            && data.len() as u64 <= chain.len() as u64 * self.g.cluster;
        if !comparable {
            return Ok(false);
        }
        let mut same = true;
        self.read_data(chain, data.len(), &mut |at, piece| {
            same &= piece == &data[at..at + piece.len()];
            Ok(())
        })?;
        Ok(same)
    }

    /// How many clusters the first table calls free, and the first of
    /// them.
    fn count_free(&self) -> (u32, u32) {
        let mut free = (2..self.g.clusters + 2).filter(|&c| self.cell(c) == 0);
        match free.next() {
            Some(first) => (free.count() as u32 + 1, first),
            None => (0, u32::MAX),
        }
    }

    /// FAT32: writes the count of free clusters where the file system
    /// keeps it, if it keeps it and has it wrong.
    fn note_free(&mut self) -> Result<(), FatError> {
        let Some(at) = self.g.info else { return Ok(()) };
        let mut sector = vec![0u8; self.g.sector as usize];
        self.area.read(at, &mut sector)?;
        let kept = long(&sector, 0) == INFO_LEAD && long(&sector, 484) == INFO_BODY && long(&sector, 508) == INFO_TAIL;
        let (free, next) = self.count_free();
        if !kept || (long(&sector, 488) == free && long(&sector, 492) == next) {
            return Ok(());
        }
        sector[488..492].copy_from_slice(&free.to_le_bytes());
        sector[492..496].copy_from_slice(&next.to_le_bytes());
        self.area.write(at, &sector)?;
        self.area.settle()
    }
}

/// The bytes `items` take of a file system with clusters of `cluster`
/// bytes at the most: each file's clusters, and two for each directory on
/// the way to one (one to make it, one more if it grows).
fn room_for(items: &[Item], cluster: u64) -> u64 {
    let files: u64 = items.iter().map(|i| (i.data.len() as u64).div_ceil(cluster).max(1) * cluster).sum();
    let mut directories = BTreeSet::new();
    for item in items {
        let mut path = item.path.trim_matches('/');
        while let Some((above, _)) = path.rsplit_once('/') {
            directories.insert(above.to_ascii_uppercase());
            path = above;
        }
    }
    files + (directories.len() as u64 + 1) * 2 * cluster
}

/// Makes a FAT32 file system of the sectors `span` of `disk`, named
/// `label` (11 characters at most) and numbered `id`, holding `items`.
/// What the sectors held is lost, and never read. `progress` is told the
/// bytes of the items written so far, and says whether to go on.
pub fn make<D: Sectors>(
    disk: &mut D,
    span: Span,
    label: &str,
    id: u32,
    items: &[Item],
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<(), FatError> {
    let mut area = Area::new(disk, span)?;
    let unit = area.unit;
    let g = Geometry::fresh(span.sectors(), unit as u64, id)?;
    let (needed, free) = (room_for(items, g.cluster), u64::from(g.clusters - 1) * g.cluster);
    if needed > free {
        return Err(FatError::Full { needed, free });
    }
    // No file system, whatever was here, until this one is whole.
    area.write(0, &vec![0u8; unit])?;
    area.settle()?;
    // Nothing before the tables; the tables, with the first directory's
    // cluster taken; the first directory, which holds the name.
    area.write(unit as u64, &vec![0u8; g.tables as usize - unit])?;
    let mut table = vec![0u8; g.table_bytes as usize];
    table[..8].copy_from_slice(&[0xF8, 0xFF, 0xFF, 0x0F, 0xFF, 0xFF, 0xFF, 0x0F]);
    g.put(&mut table, 2, g.end());
    for copy in 0..g.copies {
        area.write(g.tables + copy * g.table_bytes, &table)?;
    }
    let mut name = *b"NO NAME    ";
    let mut root = vec![0u8; g.cluster as usize];
    if label.bytes().any(nameable) {
        name = [b' '; 11];
        for (to, from) in name.iter_mut().zip(label.bytes().filter(|&b| nameable(b))) {
            *to = from.to_ascii_uppercase();
        }
        root[..SLOT].copy_from_slice(&short_entry(&name, LABEL, 0, 0, Stamp::now()));
    }
    area.write(g.at(2), &root)?;
    area.settle()?;

    let mut fat = Fat { area, g, table, changed: BTreeSet::new(), held: BTreeSet::new(), hint: 2 };
    let mut done = 0;
    for item in items {
        fat.put(item, &mut done, progress)?;
    }
    // What says it is a file system: the count of free clusters and its
    // copy, the first sector's copy, and last the first sector.
    let (free, next) = fat.count_free();
    let (first, info) = (fat.g.boot_sector(&name, span.first), fat.g.info_sector(free, next));
    let sector = fat.g.sector;
    fat.area.write(sector, &info)?;
    fat.area.write(u64::from(BACKUP) * sector, &first)?;
    fat.area.write((u64::from(BACKUP) + 1) * sector, &info)?;
    fat.area.settle()?;
    fat.area.write(0, &first)?;
    fat.area.settle()
}

/// Writes `items` into the FAT file system the sectors `span` of `disk`
/// hold, beside what is there, each change in the order that keeps that
/// file system sound whenever the power goes (see the module's
/// documentation). A file system that has faults already is refused, and
/// not written to.
pub fn add<D: Sectors>(
    disk: &mut D,
    span: Span,
    items: &[Item],
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<(), FatError> {
    let mut fat = Fat::open(disk, span)?;
    fat.audit()?;
    let (needed, free) = (room_for(items, fat.g.cluster), fat.free());
    if needed > free {
        return Err(FatError::Full { needed, free });
    }
    let mut done = 0;
    for item in items {
        if let Err(e) = fat.put(item, &mut done, progress) {
            // What was added before it stays, and the count of free
            // clusters says so, if the disk takes that.
            let _ = fat.note_free();
            return Err(e);
        }
    }
    fat.note_free()
}

/// The free bytes of the FAT file system in the sectors `span` of `disk`:
/// also whether it is one that files can be added to at all.
pub fn free<D: Sectors>(disk: &mut D, span: Span) -> Result<u64, FatError> {
    let mut fat = Fat::open(disk, span)?;
    fat.audit()?;
    Ok(fat.free())
}

/// The room `items` need of a FAT file system, whatever its clusters: as
/// if they were its largest (32 KiB).
pub fn needed(items: &[Item]) -> u64 {
    room_for(items, 32 * 1024)
}

/// Whether the file system holds a file of this path.
pub fn holds<D: Sectors>(disk: &mut D, span: Span, path: &str) -> Result<bool, FatError> {
    Ok(Fat::open(disk, span)?.lookup(path)?.is_some_and(|e| !e.is_directory()))
}

/// What the file of this path holds, if there is one and it is of `most`
/// bytes at the most.
pub fn read<D: Sectors>(disk: &mut D, span: Span, path: &str, most: usize) -> Result<Option<Vec<u8>>, FatError> {
    let mut fat = Fat::open(disk, span)?;
    let Some(entry) = fat.lookup(path)?.filter(|e| !e.is_directory() && e.size as usize <= most) else {
        return Ok(None);
    };
    let chain = fat.chain(entry.first)?;
    let mut data = Vec::with_capacity(entry.size as usize);
    fat.read_data(&chain, entry.size as usize, &mut |_, piece| {
        data.extend_from_slice(piece);
        Ok(())
    })?;
    Ok(Some(data))
}

/// The number of the file system (its volume serial number).
pub fn id<D: Sectors>(disk: &mut D, span: Span) -> Result<u32, FatError> {
    Ok(Fat::open(disk, span)?.g.id)
}

/// Reads `items` back from the file system in the sectors `span` of
/// `disk`, and compares each with what it was to hold.
pub fn check<D: Sectors>(
    disk: &mut D,
    span: Span,
    items: &[Item],
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<(), FatError> {
    let mut fat = Fat::open(disk, span)?;
    let mut done = 0u64;
    for item in items {
        let differs = || FatError::Differs(item.path.to_string());
        let entry = fat.lookup(item.path)?.filter(|e| !e.is_directory()).ok_or_else(differs)?;
        let chain = fat.chain(entry.first).map_err(|_| differs())?;
        if entry.size as usize != item.data.len() || item.data.len() as u64 > chain.len() as u64 * fat.g.cluster {
            return Err(differs());
        }
        fat.read_data(&chain, item.data.len(), &mut |at, piece| {
            if piece != &item.data[at..at + piece.len()] {
                return Err(differs());
            }
            if progress(done + (at + piece.len()) as u64) { Ok(()) } else { Err(FatError::Stopped) }
        })?;
        done += item.data.len() as u64;
    }
    Ok(())
}
