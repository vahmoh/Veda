// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a disk holds, and the ways Veda can go on it.
//!
//! A [`Survey`] reads a disk and changes nothing. It says how the disk is
//! divided and what each part is, as a person would name it: the
//! partition's type says whose it is, and where the type says little
//! (Windows' data partitions and Linux's share one on many disks) the
//! first bytes of its file system say more ([`Content`]). It then says, for
//! each way of installing, whether the disk can take it, and in words why
//! not:
//!
//! * **beside what is there**, in the largest free space, where the disk
//!   has a GUID partition table that is whole and consistent
//!   (`disks::gpt::Table::open_to_change`), free space enough, and an
//!   EFI system partition with room for Veda's loader (or room to make
//!   one);
//! * **on the whole disk**, where it is large enough;
//! * **anew over a Veda already there**, where that Veda's partitions are
//!   found and its system partition takes this version.
//!
//! The survey's token stands for the disk as it was read: an installation
//! begins only on a disk whose token is still the one its survey gave.

use disks::gpt::{GptError, Mbr, Partition, Table};
use disks::kinds::Kind;
use disks::layout::{self, Esp, Guids, Plan, PlanError, Present, Room};
use disks::{GIB, Guid, MIB, Sectors, Span};
use proto::installer::{Disk, Failure, InstallError, Mode, Owner, Part, Room as Offered, Table as Divided};

use crate::fat::{self, FatError};

/// The sector size of the disks Veda installs on: the home partition's
/// format counts in sectors of this size.
pub const SECTOR: u32 = 512;

/// What an installation needs of a disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Needs {
    /// The bytes of the files on Veda's system partition.
    pub system: u64,
    /// The free bytes Veda's files need on the EFI system partition.
    pub esp: u64,
}

/// A size as people read it: `23.4 GB`, `512 MB` (of 1024s, as Windows'
/// disk management counts, where room for Veda is made).
pub fn size_text(bytes: u64) -> String {
    if bytes >= GIB { format!("{:.1} GB", bytes as f64 / GIB as f64) } else { format!("{} MB", bytes.div_ceil(MIB)) }
}

/// What a partition's first bytes say it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    Ntfs,
    /// A Windows volume encrypted with BitLocker.
    BitLocker,
    ExFat,
    Fat,
    /// ext2, ext3 or ext4.
    Ext,
    Btrfs,
    Xfs,
    /// A Linux volume encrypted with LUKS.
    Luks,
    Swap,
    Unknown,
}

impl Content {
    /// What the sectors `span` of `disk` begin with.
    pub fn of<D: Sectors>(disk: &mut D, span: Span) -> Content {
        let sector = disk.sector_size() as usize;
        let mut head = vec![0u8; 4096];
        let whole = (span.sectors() as usize).saturating_mul(sector);
        if whole < head.len() || disk.read(span.first, &mut head).is_err() {
            return Content::Unknown;
        }
        let at = |offset: usize, magic: &[u8]| head[offset..].starts_with(magic);
        if at(3, b"NTFS    ") {
            Content::Ntfs
        } else if at(3, b"-FVE-FS-") {
            Content::BitLocker
        } else if at(3, b"EXFAT   ") {
            Content::ExFat
        } else if at(0, b"XFSB") {
            Content::Xfs
        } else if at(0, b"LUKS\xBA\xBE") {
            Content::Luks
        } else if at(1080, &[0x53, 0xEF]) {
            Content::Ext
        } else if at(4086, b"SWAPSPACE2") || at(4086, b"SWAP-SPACE") {
            Content::Swap
        } else if at(510, &[0x55, 0xAA]) && (at(82, b"FAT32") || at(54, b"FAT1")) {
            Content::Fat
        } else {
            // Btrfs keeps its first superblock 64 KiB in.
            let mut block = vec![0u8; 4096];
            let lba = span.first + (65_536 / sector) as u64;
            let inside = whole >= 65_536 + block.len();
            if inside && disk.read(lba, &mut block).is_ok() && block[64..].starts_with(b"_BHRfS_M") {
                Content::Btrfs
            } else {
                Content::Unknown
            }
        }
    }
}

/// Whose a partition of type `kind` holding `content` is, and what to
/// call it.
fn name(kind: Kind, content: Content) -> (Owner, &'static str) {
    match (kind, content) {
        (Kind::EfiSystem, _) => (Owner::Firmware, "EFI system partition"),
        (Kind::WindowsSystem, _) => (Owner::Windows, "Windows (system)"),
        (Kind::VedaSystem, _) => (Owner::Veda, "Veda"),
        (Kind::VedaHome, _) => (Owner::Veda, "Veda (home)"),
        (Kind::VedaModels, _) => (Owner::Veda, "Veda (language models)"),
        (Kind::Apple, _) => (Owner::Apple, "macOS"),
        (Kind::LinuxSwap, _) | (_, Content::Swap) => (Owner::Linux, "Linux (swap)"),
        (Kind::BiosBoot, _) => (Owner::Other, "Boot loader"),
        (_, Content::BitLocker) => (Owner::Windows, "Windows, encrypted (BitLocker)"),
        (_, Content::Ntfs) => (Owner::Windows, "Windows (NTFS)"),
        (_, Content::Luks) => (Owner::Linux, "Linux, encrypted (LUKS)"),
        (_, Content::Ext) => (Owner::Linux, "Linux (ext4)"),
        (_, Content::Btrfs) => (Owner::Linux, "Linux (Btrfs)"),
        (_, Content::Xfs) => (Owner::Linux, "Linux (XFS)"),
        (Kind::Linux, _) => (Owner::Linux, "Linux"),
        (_, Content::ExFat) => (Owner::Other, "Shared files (exFAT)"),
        (_, Content::Fat) => (Owner::Other, "Shared files (FAT)"),
        (Kind::Windows, _) => (Owner::Other, "Files"),
        (Kind::Other, _) => (Owner::Other, "Another system"),
    }
}

/// A disk as it was read, and what an installation on it would go by.
#[derive(Debug, Clone)]
pub struct Survey {
    /// What its people are shown. The caller names it (`id`, `model`).
    pub disk: Disk,
    /// Its partition table, if it is one Veda changes.
    pub table: Option<Table>,
    /// The room for Veda beside what is there, if there is any.
    pub room: Option<Room>,
    /// The partitions of a Veda already there, if one is whole.
    pub present: Option<Present>,
}

/// The parts of a disk divided by `table`, in the order they lie: its
/// partitions, and the free spaces of a mebibyte and more. The partitions
/// in `new` are an installation's, not yet on the disk.
fn parts<D: Sectors>(disk: &mut D, table: &Table, new: &[Span]) -> Vec<Part> {
    let sector = u64::from(table.sector_size());
    let mut found: Vec<(Span, Option<Partition>)> = table.partitions().into_iter().map(|p| (p.span, Some(p))).collect();
    found.extend(table.free(layout::ALIGN / sector).into_iter().map(|span| (span, None)));
    found.sort_by_key(|(span, _)| span.first);
    found
        .into_iter()
        .map(|(span, partition)| {
            let fresh = new.contains(&span);
            let (owner, label, name) = match partition {
                None => (Owner::Free, "Free space", String::new()),
                Some(p) => {
                    let kind = Kind::of(&p.type_guid);
                    let content = if fresh { Content::Unknown } else { Content::of(disk, span) };
                    let (owner, label) = name(kind, content);
                    (owner, label, p.name)
                }
            };
            Part {
                owner,
                label: label.into(),
                name,
                start: span.first * sector,
                size: span.sectors() * sector,
                new: fresh,
            }
        })
        .collect()
}

/// The parts of a disk with the older partition table in `first`, its
/// first sector: the four it lists, not what an extended one holds.
fn old_parts<D: Sectors>(disk: &mut D, first: &[u8]) -> Vec<Part> {
    let sector = u64::from(disk.sector_size());
    let mut found = Vec::new();
    for entry in first[446..510].as_chunks::<16>().0 {
        let kind = entry[4];
        let start = u64::from(u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]));
        let count = u64::from(u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]));
        if kind == 0 || count == 0 || start.checked_add(count).is_none_or(|end| end > disk.sectors()) {
            continue;
        }
        let span = Span { first: start, last: start + count - 1 };
        let (owner, label) = match kind {
            0x05 | 0x0F | 0x85 => (Owner::Other, "More partitions (extended)"),
            0x82 => (Owner::Linux, "Linux (swap)"),
            0x83 | 0x8E | 0xFD => name(Kind::Linux, Content::of(disk, span)),
            0xEF => (Owner::Firmware, "EFI system partition"),
            0xAF | 0xA8 | 0xAB => (Owner::Apple, "macOS"),
            _ => name(Kind::Windows, Content::of(disk, span)),
        };
        found.push(Part {
            owner,
            label: label.into(),
            name: String::new(),
            start: start * sector,
            size: count * sector,
            new: false,
        });
    }
    found.sort_by_key(|p| p.start);
    found
}

/// The other systems that `parts` are of, in words.
fn systems(parts: &[Part]) -> Vec<String> {
    [(Owner::Windows, "Windows"), (Owner::Linux, "Linux"), (Owner::Apple, "macOS")]
        .into_iter()
        .filter(|(owner, _)| parts.iter().any(|p| p.owner == *owner))
        .map(|(_, name)| name.into())
        .collect()
}

/// A number that stands for what was read of the disk (FNV-1a).
struct Token(u64);

impl Token {
    fn new() -> Token {
        Token(0xCBF2_9CE4_8422_2325)
    }

    fn add(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
}

const TOO_SMALL: &str = "The disk is too small for Veda";
const UNREADABLE: &str = "The disk cannot be read.";
/// How much of an undivided disk's start is zeros for the disk to count as
/// empty.
const BLANK_HEAD: usize = 2 << 20;

/// The whole of a disk of `size` bytes as one part in use, which `label`
/// names: a disk that Veda cannot say is empty is not shown, or erased, as
/// one that is.
fn in_use(size: u64, label: &str) -> Part {
    Part { owner: Owner::Other, label: label.into(), name: String::new(), start: 0, size, new: false }
}

/// Why Veda's files cannot go on the EFI system partition in `span`, if
/// they cannot.
fn esp_refusal<D: Sectors>(disk: &mut D, span: Span, needs: &Needs) -> Option<String> {
    match fat::free(disk, span) {
        Ok(free) if free >= needs.esp => None,
        Ok(free) => Some(format!(
            "The EFI system partition, which the computer starts from, has {} free, and Veda's loader needs {}.",
            size_text(free),
            size_text(needs.esp)
        )),
        Err(FatError::Faulty(why)) => Some(format!(
            "The EFI system partition, which the computer starts from, has faults ({why}). Have the system that \
             uses it check the disk, then install Veda again."
        )),
        Err(_) => Some(
            "The EFI system partition, which the computer starts from, does not hold a file system Veda can read."
                .into(),
        ),
    }
}

/// Reads `disk` and says what Veda can do with it.
pub fn survey<D: Sectors>(disk: &mut D, needs: &Needs) -> Survey {
    let sector = disk.sector_size();
    let size = disk.sectors().saturating_mul(u64::from(sector));
    let mut out = Disk {
        id: String::new(),
        model: String::new(),
        size,
        table: Divided::None,
        parts: Vec::new(),
        systems: Vec::new(),
        bitlocker: false,
        beside: None,
        beside_why: String::new(),
        whole: false,
        whole_why: String::new(),
        renew: false,
        renew_why: String::new(),
        token: 0,
    };
    let mut token = Token::new();
    token.add(&size.to_le_bytes());
    token.add(&sector.to_le_bytes());

    let mut first = vec![0u8; sector.max(SECTOR) as usize];
    if sector == 0 || disk.sectors() == 0 || disk.read(0, &mut first[..sector as usize]).is_err() {
        out.beside_why = UNREADABLE.into();
        out.whole_why = UNREADABLE.into();
        out.token = token.0;
        return Survey { disk: out, table: None, room: None, present: None };
    }
    token.add(&first);

    // The whole disk: whatever it holds, if it is large enough.
    let placeholder = Guid::random([0x5A; 16]);
    if sector != SECTOR {
        out.whole_why =
            format!("The disk's sectors are of {sector} bytes: Veda installs on disks with sectors of 512.");
    } else {
        match layout::whole_disk(sector, disk.sectors(), needs.system, placeholder) {
            Ok(_) => out.whole = true,
            Err(PlanError::NoRoom { needed, .. }) => {
                out.whole_why =
                    format!("{TOO_SMALL}: it has {}, and Veda needs {}.", size_text(size), size_text(needed));
            }
            Err(_) => out.whole_why = format!("{TOO_SMALL}."),
        }
    }

    let mut survey = Survey { disk: out, table: None, room: None, present: None };
    let out = &mut survey.disk;
    match Table::open(disk) {
        Ok(read) => {
            out.parts = parts(disk, &read, &[]);
            // A table with no partitions under an older table that has
            // some: the older one is the disk's, and its partitions are
            // what erasing the disk would lose.
            if read.partitions().is_empty() && Mbr::of(&first) == Mbr::Legacy {
                let old = old_parts(disk, &first);
                if !old.is_empty() {
                    out.parts = old;
                }
            }
            token.add(&read.disk_guid().0);
            for p in read.partitions() {
                token.add(&p.type_guid.0);
                token.add(&p.guid.0);
                token.add(&p.span.first.to_le_bytes());
                token.add(&p.span.last.to_le_bytes());
            }
            let veda = read.partitions().iter().any(|p| Kind::of(&p.type_guid).is_veda());
            match Table::open_to_change(disk) {
                Err(e) => {
                    out.table = Divided::Faulty;
                    let why = match e {
                        GptError::Disk(_) => UNREADABLE.to_string(),
                        e => format!(
                            "Veda does not change this disk's partition table ({e}). A partition tool of the system \
                             that uses the disk can repair it."
                        ),
                    };
                    out.beside_why.clone_from(&why);
                    if veda {
                        out.renew_why = why;
                    }
                }
                Ok(_) if sector != SECTOR => {
                    out.table = Divided::Gpt;
                    out.beside_why.clone_from(&out.whole_why);
                    if veda {
                        out.renew_why.clone_from(&out.whole_why);
                    }
                }
                Ok(table) => {
                    out.table = Divided::Gpt;
                    beside(disk, &table, needs, &mut survey);
                    if veda {
                        renew(disk, &table, needs, &mut survey);
                    }
                    survey.table = Some(table);
                }
            }
        }
        Err(GptError::Disk(_)) => {
            out.table = Divided::Faulty;
            out.parts = vec![in_use(size, "In use: its partition table cannot be read")];
            out.beside_why = UNREADABLE.into();
        }
        Err(_) => match Mbr::of(&first) {
            Mbr::Legacy => {
                out.table = Divided::Mbr;
                out.parts = old_parts(disk, &first);
                // A table that lists nothing Veda can place is no empty
                // disk's: a file system that begins like one, or
                // partitions it does not make out.
                if out.parts.is_empty() {
                    out.parts = vec![in_use(size, "In use, not divided as Veda can read")];
                }
                out.beside_why = "This disk has the older partition table of BIOS computers (MBR), which Veda does \
                                  not add to. Veda can take the whole disk."
                    .into();
            }
            Mbr::Protective | Mbr::Hybrid => {
                out.table = Divided::Faulty;
                // What its partitions hold is still there, for a tool
                // that can repair the table.
                out.parts = vec![in_use(size, "In use: its partition table is damaged")];
                out.beside_why = "The disk's partition table is damaged, and Veda does not change it. A partition \
                                  tool of the system that uses the disk can repair it."
                    .into();
            }
            Mbr::None => {
                // Not divided. A new disk is zeros where a file system
                // would begin; anything else is in use, by something Veda
                // does not know. File systems that take a disk whole keep
                // what says so up to a megabyte in (Btrfs, ReiserFS and
                // UFS at 64 KiB, VMFS at 1 MiB), past where a partition
                // table would be: the first [`BLANK_HEAD`] bytes are read.
                let mut head = vec![0u8; BLANK_HEAD];
                let blank =
                    size >= head.len() as u64 && disk.read(0, &mut head).is_ok() && head.iter().all(|&b| b == 0);
                let (owner, label) = if blank { (Owner::Free, "Empty") } else { (Owner::Other, "In use, not divided") };
                out.parts = vec![Part { owner, label: label.into(), name: String::new(), start: 0, size, new: false }];
                out.beside_why = if blank {
                    "The disk is empty: Veda takes the whole of it.".into()
                } else {
                    "The disk is not divided into partitions, so nothing can go beside what it holds.".into()
                };
            }
        },
    }
    let out = &mut survey.disk;
    out.systems = systems(&out.parts);
    out.bitlocker = out.parts.iter().any(|p| p.label.contains("BitLocker"));
    out.token = token.0;
    survey
}

/// Whether Veda can go beside what the disk of `table` holds.
fn beside<D: Sectors>(disk: &mut D, table: &Table, needs: &Needs, survey: &mut Survey) {
    let why = match layout::room(table, needs.system) {
        Ok(room) => {
            let esp = room.esp.and_then(|index| table.partition(index));
            match esp.and_then(|esp| esp_refusal(disk, esp.span, needs)) {
                Some(why) => why,
                None => {
                    survey.disk.beside = Some(Offered { least: room.least, most: room.most });
                    survey.room = Some(room);
                    return;
                }
            }
        }
        Err(PlanError::VedaPresent) => "Veda is on this disk already. Install it anew over the one there, which \
                                        keeps your files, or let Veda take the whole disk."
            .into(),
        Err(PlanError::NoRoom { largest, needed }) => {
            let has = if largest < MIB {
                "this disk has none".into()
            } else {
                format!("the largest this disk has is {}", size_text(largest))
            };
            format!(
                "Veda needs {} of free space in one piece, and {has}. Make room from the system that uses the disk \
                 (in Windows: Disk Management, Shrink Volume), then install Veda again.",
                size_text(needed)
            )
        }
        Err(PlanError::TableFull) => "The disk's partition table has no entries left for Veda's partitions.".into(),
        Err(PlanError::Table(e)) => format!("Veda does not change this disk's partition table ({e})."),
    };
    survey.disk.beside_why = why;
}

/// Whether the Veda on the disk of `table` can be installed anew.
fn renew<D: Sectors>(disk: &mut D, table: &Table, needs: &Needs, survey: &mut Survey) {
    let sector = u64::from(table.sector_size());
    let Some(present) = layout::present(table) else {
        survey.disk.renew_why =
            "The Veda on this disk is not whole: one of its partitions is missing. Veda can take the whole disk."
                .into();
        return;
    };
    let system = table.partition(present.system).map_or(0, |p| p.span.sectors() * sector);
    let why = if system < layout::system_least(needs.system) {
        Some(format!(
            "The system partition of the Veda on this disk has {}, and this version needs {}.",
            size_text(system),
            size_text(layout::system_least(needs.system))
        ))
    } else {
        match present.esp.and_then(|index| table.partition(index)) {
            None => Some("The disk has no EFI system partition for Veda's loader.".into()),
            Some(esp) => esp_refusal(disk, esp.span, needs),
        }
    };
    match why {
        Some(why) => survey.disk.renew_why = why,
        None => {
            survey.disk.renew = true;
            survey.present = Some(present);
        }
    }
}

/// GUIDs that stand for those an installation would make, where only the
/// places of its partitions matter.
fn placeholders() -> Guids {
    let guid = |n: u8| Guid::random([n; 16]);
    Guids { esp: guid(0xE1), system: guid(0xE2), home: guid(0xE3), models: guid(0xE4) }
}

/// Where an installation of `mode` taking `space` bytes would put Veda on
/// the disk of `survey`: the table after it, and the plan (none for a
/// Veda installed anew, whose table stays). Its partitions get `guids`,
/// and a disk taken whole `disk_guid`.
pub fn planned(
    survey: &Survey,
    mode: Mode,
    space: u64,
    needs: &Needs,
    guids: &Guids,
    disk_guid: Guid,
) -> Result<(Table, Option<Plan>), Failure> {
    let unsuitable = |why: &str| Failure::new(InstallError::Unsuitable, why);
    match mode {
        Mode::Beside => {
            let (Some(table), Some(room)) = (&survey.table, &survey.room) else {
                return Err(unsuitable(&survey.disk.beside_why));
            };
            let plan = room.plan(space);
            let mut after = table.clone();
            plan.apply(&mut after, guids).map_err(|e| unsuitable(&e.to_string()))?;
            Ok((after, Some(plan)))
        }
        Mode::Whole => {
            if !survey.disk.whole {
                return Err(unsuitable(&survey.disk.whole_why));
            }
            let sectors = survey.disk.size / u64::from(SECTOR);
            let (mut table, plan) =
                layout::whole_disk(SECTOR, sectors, needs.system, disk_guid).map_err(|e| unsuitable(&e.to_string()))?;
            plan.apply(&mut table, guids).map_err(|e| unsuitable(&e.to_string()))?;
            Ok((table, Some(plan)))
        }
        Mode::Renew => match (&survey.table, survey.present) {
            (Some(table), Some(_)) => Ok((table.clone(), None)),
            _ => Err(unsuitable(&survey.disk.renew_why)),
        },
    }
}

/// The partitions a plan makes.
pub fn made(plan: &Plan) -> Vec<Span> {
    let mut spans = vec![plan.system, plan.home];
    spans.extend(plan.models);
    if let Esp::New(span) = plan.esp {
        spans.push(span);
    }
    spans
}

/// What the disk of `survey` would hold after an installation of `mode`
/// taking `space` bytes.
pub fn preview<D: Sectors>(
    disk: &mut D,
    survey: &Survey,
    mode: Mode,
    space: u64,
    needs: &Needs,
) -> Result<Vec<Part>, Failure> {
    let (table, plan) = planned(survey, mode, space, needs, &placeholders(), Guid::random([0x5A; 16]))?;
    let new = match (&plan, survey.present) {
        (Some(plan), _) => made(plan),
        // Installed anew: the system partition is written again.
        (None, Some(present)) => table.partition(present.system).map(|p| p.span).into_iter().collect(),
        (None, None) => Vec::new(),
    };
    let mut parts = parts(disk, &table, &new);
    if mode == Mode::Whole {
        // Nothing of what the disk held is left to read.
        for part in parts.iter_mut().filter(|p| p.owner != Owner::Free) {
            part.new = true;
        }
    }
    Ok(parts)
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/installer/survey/tests.rs"]
pub(crate) mod tests;
