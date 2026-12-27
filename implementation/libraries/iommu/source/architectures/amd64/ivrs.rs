// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! The IVRS table: where the firmware says an AMD machine's IOMMUs are,
//! which devices each translates and under which requester ids, and which
//! memory devices use before the system takes over (AMD I/O Virtualization
//! Technology specification, publication 48882, chapter 5).
//!
//! A unit is described by an IVHD block of one of three types, and firmware
//! (QEMU among it) often describes each unit twice, so that older systems
//! find the type they know. [`parse`] keeps one of each unit: the block of
//! the latest type.

use alloc::vec::Vec;
use core::ops::Range;

/// IVHD block types.
const IVHD_BASIC: u8 = 0x10;
const IVHD_EXTENDED: u8 = 0x11;
const IVHD_NAMED: u8 = 0x40;

/// IVMD block types: every device, one, a range.
pub const IVMD_ALL: u8 = 0x20;
pub const IVMD_SELECT: u8 = 0x21;
pub const IVMD_RANGE: u8 = 0x22;

/// IVMD flags: the memory is to be mapped where it is; devices read it;
/// devices write it; the units do not translate it.
pub const IVMD_UNITY: u8 = 1 << 0;
pub const IVMD_READ: u8 = 1 << 1;
pub const IVMD_WRITE: u8 = 1 << 2;
pub const IVMD_EXCLUSION: u8 = 1 << 3;

/// The variety of a special device entry: an I/O APIC, or an HPET.
pub const VARIETY_IOAPIC: u8 = 1;
pub const VARIETY_HPET: u8 = 2;

/// What the table's information field (`IVinfo`) says of every unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IvInfo(pub u32);

impl IvInfo {
    /// The units have an extended feature register, whose image the IVHD
    /// blocks of types 11h and 40h hold.
    pub fn efr_supported(&self) -> bool {
        self.0 & 1 != 0
    }

    /// The width of guests' virtual addresses, as encoded.
    pub fn gva_size(&self) -> u8 {
        ((self.0 >> 5) & 7) as u8
    }

    /// The width of physical addresses, in bits.
    pub fn physical_size(&self) -> u8 {
        ((self.0 >> 8) & 0x7F) as u8
    }

    /// The width of devices' virtual addresses, in bits.
    pub fn virtual_size(&self) -> u8 {
        ((self.0 >> 15) & 0x7F) as u8
    }
}

/// The devices `first..=last` (requester ids) that a unit's block names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Devices {
    pub first: u16,
    pub last: u16,
    /// Every device of the segment: it names none by itself.
    pub all: bool,
    /// The requester id their requests carry, when it is not their own (a
    /// bridge puts its own in their place).
    pub alias: Option<u16>,
    /// The firmware's data settings (which interrupts pass), and those of
    /// an extended entry.
    pub setting: u8,
    pub extended: u32,
}

impl Devices {
    fn has(&self, sid: u16) -> bool {
        (self.first..=self.last).contains(&sid)
    }
}

/// An I/O APIC or HPET, which raises its interrupts under the requester id
/// `source`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Special {
    pub variety: u8,
    /// The I/O APIC's id, or the HPET's number.
    pub handle: u8,
    pub source: u16,
    pub setting: u8,
}

/// A device of the ACPI namespace, which the table names by its ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub source: u16,
    pub setting: u8,
    pub hid: [u8; 8],
    pub cid: [u8; 8],
    /// How `uid` is written: 0 absent, 1 an integer, 2 a string.
    pub uid_format: u8,
    pub uid: Vec<u8>,
}

/// A unit, as an IVHD block describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// The block's type (10h, 11h or 40h).
    pub kind: u8,
    pub flags: u8,
    pub segment: u16,
    /// Where its registers are.
    pub base: u64,
    /// The requester id of its own PCI function, and where its capability
    /// is in that function's configuration space.
    pub device_id: u16,
    pub capability: u16,
    /// Its MSI number and unit id.
    pub info: u16,
    /// The image of its extended feature register (types 11h and 40h).
    pub features: Option<u64>,
    pub devices: Vec<Devices>,
    pub special: Vec<Special>,
    pub named: Vec<Named>,
}

impl Unit {
    fn has_entries(&self) -> bool {
        !(self.devices.is_empty() && self.special.is_empty() && self.named.is_empty())
    }

    /// Whether an entry names `sid` by itself or in a range.
    fn names(&self, sid: u16) -> bool {
        self.devices.iter().any(|d| !d.all && d.has(sid))
            || self.special.iter().any(|s| s.source == sid)
            || self.named.iter().any(|n| n.source == sid)
    }
}

/// Memory that devices use for the firmware (IVMD), as VT-d's RMRRs are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reserved {
    /// [`IVMD_ALL`], [`IVMD_SELECT`] or [`IVMD_RANGE`].
    pub kind: u8,
    pub flags: u8,
    /// The devices it is for (both inclusive; meaningless for every one).
    pub first: u16,
    pub last: u16,
    pub base: u64,
    pub length: u64,
}

impl Reserved {
    /// Whether it is memory of device `sid`'s.
    pub fn applies(&self, sid: u16) -> bool {
        self.kind == IVMD_ALL || (self.first..=self.last).contains(&sid)
    }

    /// Whether the devices have to reach it where it is (an identity
    /// mapping, or an exclusion range).
    pub fn confines(&self) -> bool {
        self.flags & (IVMD_UNITY | IVMD_EXCLUSION) != 0
    }

    /// The memory, end exclusive, if it is whole pages. A firmware's that
    /// is not says nothing certain of what its devices use: they cannot be
    /// confined, and stay the host's.
    pub fn range(&self) -> Option<Range<u64>> {
        let end = self.base.checked_add(self.length)?;
        (self.length > 0 && self.base.is_multiple_of(4096) && self.length.is_multiple_of(4096))
            .then_some(self.base..end)
    }
}

/// The table, read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ivrs {
    pub info: IvInfo,
    /// One for each unit, however many blocks describe it.
    pub units: Vec<Unit>,
    pub reserved: Vec<Reserved>,
    /// Blocks that described a unit again with the same type, left out.
    pub duplicates: usize,
}

/// What is wrong with a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IvrsError {
    NotIvrs,
    Truncated,
    Malformed,
}

impl core::fmt::Display for IvrsError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            IvrsError::NotIvrs => f.write_str("not an IVRS table"),
            IvrsError::Truncated => f.write_str("the table is cut short"),
            IvrsError::Malformed => f.write_str("a device entry makes no sense"),
        }
    }
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u32_at(b, at) as u64 | (u32_at(b, at + 4) as u64) << 32
}

/// How many bytes the entry at the start of `b` takes: its type's two high
/// bits say, but for the variable ones, of which only the ACPI device's is
/// known.
fn entry_size(b: &[u8]) -> Result<usize, IvrsError> {
    let size = match b[0] >> 6 {
        0 => 4,
        1 => 8,
        2 => 16,
        _ if b[0] == 0xF0 => 22 + *b.get(21).ok_or(IvrsError::Truncated)? as usize,
        _ => return Err(IvrsError::Malformed),
    };
    if size > b.len() { Err(IvrsError::Truncated) } else { Ok(size) }
}

/// Reads a unit's device entries `b` into `unit`.
fn entries(mut b: &[u8], unit: &mut Unit) -> Result<(), IvrsError> {
    // A range that an entry opened: the next closes it.
    let mut open: Option<Devices> = None;
    while !b.is_empty() {
        let e = &b[..entry_size(b)?];
        b = &b[e.len()..];
        let kind = e[0];
        if let Some(mut range) = open.take() {
            if kind != 0x04 {
                return Err(IvrsError::Malformed);
            }
            range.last = u16_at(e, 1);
            if range.last < range.first {
                return Err(IvrsError::Malformed);
            }
            unit.devices.push(range);
            continue;
        }
        let one = |alias: Option<u16>, extended: u32| Devices {
            first: u16_at(e, 1),
            last: u16_at(e, 1),
            all: false,
            alias,
            setting: e[3],
            extended,
        };
        match kind {
            // Padding.
            0x00 | 0x40 => {}
            0x01 => unit.devices.push(Devices { first: 0, last: u16::MAX, all: true, ..one(None, 0) }),
            0x02 => unit.devices.push(one(None, 0)),
            0x03 => open = Some(one(None, 0)),
            0x04 => return Err(IvrsError::Malformed),
            0x42 => unit.devices.push(one(Some(u16_at(e, 5)), 0)),
            0x43 => open = Some(one(Some(u16_at(e, 5)), 0)),
            0x46 => unit.devices.push(one(None, u32_at(e, 4))),
            0x47 => open = Some(one(None, u32_at(e, 4))),
            0x48 => unit.special.push(Special { setting: e[3], handle: e[4], source: u16_at(e, 5), variety: e[7] }),
            0xF0 => {
                let (mut hid, mut cid) = ([0; 8], [0; 8]);
                hid.copy_from_slice(&e[4..12]);
                cid.copy_from_slice(&e[12..20]);
                unit.named.push(Named {
                    source: u16_at(e, 1),
                    setting: e[3],
                    hid,
                    cid,
                    uid_format: e[20],
                    uid: e[22..].to_vec(),
                });
            }
            // A type from a later revision, of a size its type says.
            _ => {}
        }
    }
    if open.is_some() { Err(IvrsError::Truncated) } else { Ok(()) }
}

/// Reads an IVHD block `b` (all of it).
fn ivhd(b: &[u8]) -> Result<Unit, IvrsError> {
    let kind = b[0];
    let header = if kind == IVHD_BASIC { 24 } else { 40 };
    if b.len() < header {
        return Err(IvrsError::Truncated);
    }
    let mut unit = Unit {
        kind,
        flags: b[1],
        device_id: u16_at(b, 4),
        capability: u16_at(b, 6),
        base: u64_at(b, 8),
        segment: u16_at(b, 16),
        info: u16_at(b, 18),
        features: (kind != IVHD_BASIC).then(|| u64_at(b, 24)),
        devices: Vec::new(),
        special: Vec::new(),
        named: Vec::new(),
    };
    entries(&b[header..], &mut unit)?;
    Ok(unit)
}

impl Ivrs {
    /// Keeps one block for each unit: of the latest type, with the entries
    /// of the other if it has none of its own.
    fn add(&mut self, mut unit: Unit) {
        let same = |u: &&mut Unit| u.segment == unit.segment && u.base == unit.base;
        let Some(kept) = self.units.iter_mut().find(same) else {
            self.units.push(unit);
            return;
        };
        if kept.kind == unit.kind {
            self.duplicates += 1;
            return;
        }
        if unit.kind > kept.kind {
            core::mem::swap(kept, &mut unit);
        }
        if !kept.has_entries() {
            kept.devices = unit.devices;
            kept.special = unit.special;
            kept.named = unit.named;
        }
    }

    /// The units that translate the device with requester id `sid` of
    /// `segment`: those whose blocks name it, or else those that take every
    /// device. None: the device has no unit here.
    pub fn units_for(&self, segment: u16, sid: u16) -> Vec<usize> {
        let units = || self.units.iter().enumerate().filter(|(_, u)| u.segment == segment);
        let named: Vec<usize> = units().filter(|(_, u)| u.names(sid)).map(|(i, _)| i).collect();
        if !named.is_empty() {
            return named;
        }
        units().filter(|(_, u)| u.devices.iter().any(|d| d.all)).map(|(i, _)| i).collect()
    }

    /// The requester id that the requests of device `sid` of `segment`
    /// carry: its own, unless a bridge puts another in its place.
    pub fn effective_sid(&self, segment: u16, sid: u16) -> u16 {
        self.units
            .iter()
            .filter(|u| u.segment == segment)
            .flat_map(|u| &u.devices)
            .find(|d| d.alias.is_some() && d.has(sid))
            .and_then(|d| d.alias)
            .unwrap_or(sid)
    }

    /// The requester id of I/O APIC `id`, if the table names it.
    pub fn ioapic_source(&self, id: u8) -> Option<u16> {
        self.units
            .iter()
            .flat_map(|u| &u.special)
            .find(|s| s.variety == VARIETY_IOAPIC && s.handle == id)
            .map(|s| s.source)
    }

    /// The devices of segment 0 that `r` is memory of, in order: those it
    /// names, and those whose requests carry the id of one of them.
    pub fn reserved_sources(&self, r: &Reserved) -> Vec<u16> {
        if r.kind == IVMD_ALL {
            return (0..=u16::MAX).collect();
        }
        let mut sources: Vec<u16> = (r.first..=r.last).collect();
        for d in self.units.iter().filter(|u| u.segment == 0).flat_map(|u| &u.devices) {
            if d.alias.is_some_and(|a| r.applies(a)) {
                sources.extend(d.first..=d.last);
            }
        }
        sources.sort_unstable();
        sources.dedup();
        sources
    }
}

/// Reads an IVRS table (all of it, from its header).
pub fn parse(table: &[u8]) -> Result<Ivrs, IvrsError> {
    if table.len() < 48 || &table[0..4] != b"IVRS" {
        return Err(IvrsError::NotIvrs);
    }
    let len = (u32_at(table, 4) as usize).min(table.len());
    if len < 48 {
        return Err(IvrsError::Truncated);
    }
    let mut ivrs = Ivrs { info: IvInfo(u32_at(table, 36)), ..Ivrs::default() };
    let mut at = 48;
    while at + 4 <= len {
        let kind = table[at];
        let size = u16_at(table, at + 2) as usize;
        if size < 4 || at + size > len {
            return Err(IvrsError::Truncated);
        }
        let b = &table[at..at + size];
        match kind {
            IVHD_BASIC | IVHD_EXTENDED | IVHD_NAMED => ivrs.add(ivhd(b)?),
            IVMD_ALL | IVMD_SELECT | IVMD_RANGE => {
                if size < 32 {
                    return Err(IvrsError::Truncated);
                }
                let first = u16_at(b, 4);
                let (first, last) = match kind {
                    IVMD_ALL => (0, u16::MAX),
                    IVMD_SELECT => (first, first),
                    _ => (first, u16_at(b, 6)),
                };
                if last < first {
                    return Err(IvrsError::Malformed);
                }
                ivrs.reserved.push(Reserved {
                    kind,
                    flags: b[1],
                    first,
                    last,
                    base: u64_at(b, 16),
                    length: u64_at(b, 24),
                });
            }
            _ => {}
        }
        at += size;
    }
    Ok(ivrs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    /// A table with `info` and the blocks `blocks`.
    fn table(info: u32, blocks: &[Vec<u8>]) -> Vec<u8> {
        let mut t = vec![0u8; 48];
        t[0..4].copy_from_slice(b"IVRS");
        t[8] = 2;
        t[36..40].copy_from_slice(&info.to_le_bytes());
        for b in blocks {
            t.extend_from_slice(b);
        }
        let len = t.len() as u32;
        t[4..8].copy_from_slice(&len.to_le_bytes());
        t
    }

    /// An IVHD block of type `kind` for the unit at `base`, with `entries`.
    fn block(kind: u8, base: u64, features: u64, entries: &[u8]) -> Vec<u8> {
        let header = if kind == IVHD_BASIC { 24 } else { 40 };
        let mut b = vec![0u8; header];
        b[0] = kind;
        b[2..4].copy_from_slice(&((header + entries.len()) as u16).to_le_bytes());
        b[4..6].copy_from_slice(&0x00F0u16.to_le_bytes());
        b[6..8].copy_from_slice(&0x40u16.to_le_bytes());
        b[8..16].copy_from_slice(&base.to_le_bytes());
        if kind != IVHD_BASIC {
            b[24..32].copy_from_slice(&features.to_le_bytes());
        }
        b.extend_from_slice(entries);
        b
    }

    fn ivmd(kind: u8, flags: u8, first: u16, last: u16, base: u64, length: u64) -> Vec<u8> {
        let mut b = vec![0u8; 32];
        b[0] = kind;
        b[1] = flags;
        b[2] = 32;
        b[4..6].copy_from_slice(&first.to_le_bytes());
        b[6..8].copy_from_slice(&last.to_le_bytes());
        b[16..24].copy_from_slice(&base.to_le_bytes());
        b[24..32].copy_from_slice(&length.to_le_bytes());
        b
    }

    /// The I/O APIC 0 at 00:14.0, as QEMU writes it.
    const IOAPIC: [u8; 8] = [0x48, 0, 0, 0, 0, 0xA0, 0x00, 0x01];

    /// The entries QEMU writes: a device of bus 0, a root port and the
    /// range of its bus, and the I/O APIC.
    fn qemu_entries() -> Vec<u8> {
        let mut e = vec![0x02, 0x08, 0x00, 0, 0x02, 0x10, 0x00, 0, 0x03, 0x00, 0x01, 0, 0x04, 0xFF, 0x01, 0];
        e.extend_from_slice(&IOAPIC);
        e
    }

    #[test]
    fn a_unit_described_twice_is_one() {
        // As QEMU's amd-iommu makes it: EFRSup and 40 physical bits, then a
        // 10h block and an 11h block for the same registers.
        let entries = qemu_entries();
        let both = [block(0x10, 0xFED8_0000, 0, &entries), block(0x11, 0xFED8_0000, 0x21E4, &entries)];
        let t = parse(&table(1 | 40 << 8, &both)).unwrap();
        assert!(t.info.efr_supported());
        assert_eq!((t.info.physical_size(), t.info.virtual_size(), t.info.gva_size()), (40, 0, 0));
        assert_eq!(t.units.len(), 1);
        assert_eq!(t.duplicates, 0);
        let u = &t.units[0];
        assert_eq!((u.kind, u.base, u.features), (0x11, 0xFED8_0000, Some(0x21E4)));
        assert_eq!((u.device_id, u.capability, u.segment), (0x00F0, 0x40, 0));
        assert_eq!(u.devices.len(), 3);
        assert_eq!(u.special, [Special { variety: VARIETY_IOAPIC, handle: 0, source: 0xA0, setting: 0 }]);
        assert_eq!(t.ioapic_source(0), Some(0xA0));
        assert_eq!(t.ioapic_source(1), None);
        for sid in [0x0008, 0x0010, 0x00A0, 0x0100, 0x01FF] {
            assert_eq!(t.units_for(0, sid), [0], "{sid:#x}");
            assert_eq!(t.effective_sid(0, sid), sid);
        }
        assert_eq!(t.units_for(0, 0x0200), []);
        assert_eq!(t.units_for(1, 0x0008), []);

        // The other way round, and the later type wins still.
        let t = parse(&table(1, &[both[1].clone(), both[0].clone()])).unwrap();
        assert_eq!((t.units.len(), t.units[0].kind), (1, 0x11));
        // A block without entries takes the other's.
        let bare = [block(0x10, 0xFED8_0000, 0, &entries), block(0x40, 0xFED8_0000, 7, &[])];
        let t = parse(&table(1, &bare)).unwrap();
        assert_eq!((t.units.len(), t.units[0].kind, t.units[0].devices.len()), (1, 0x40, 3));
        // The same type again is left out, and counted; another unit is not.
        let again = [both[0].clone(), both[0].clone(), block(0x10, 0xFED9_0000, 0, &entries)];
        let t = parse(&table(0, &again)).unwrap();
        assert_eq!((t.units.len(), t.duplicates), (2, 1));
    }

    #[test]
    fn every_entry_is_read() {
        let mut e = vec![0x00, 0, 0, 0, 0x01, 0, 0, 0x00];
        e.extend([0x02, 0x08, 0x00, 0xD7]);
        e.extend([0x03, 0x00, 0x01, 0x01, 0x04, 0x07, 0x01, 0]);
        e.extend([0x40, 0, 0, 0, 0, 0, 0, 0]);
        e.extend([0x42, 0x00, 0x02, 0x02, 0, 0x00, 0x05, 0]);
        e.extend([0x43, 0x00, 0x03, 0x03, 0, 0xA5, 0x00, 0, 0x04, 0xFF, 0x03, 0]);
        e.extend([0x46, 0x18, 0x00, 0x04, 0x78, 0x56, 0x34, 0x12]);
        e.extend([0x47, 0x00, 0x04, 0x05, 1, 0, 0, 0, 0x04, 0x0F, 0x04, 0]);
        e.extend(IOAPIC);
        e.extend([0x48, 0, 0, 0, 0, 0xA0, 0x00, VARIETY_HPET]);
        // An ACPI device with a string for its unique id, and one with an
        // integer.
        for (sid, format, uid) in [(0x00A5u16, 2u8, &b"UART0"[..]), (0x00A6, 1, &[3, 0, 0, 0])] {
            e.push(0xF0);
            e.extend(sid.to_le_bytes());
            e.push(0x40);
            e.extend(b"AMDI0020AMDI0020");
            e.extend([format, uid.len() as u8]);
            e.extend(uid);
        }
        // A type from later, whose size its type says.
        e.extend([0x80; 16]);
        let t = parse(&table(1, &[block(0x40, 0xFEB8_0000, 0, &e)])).unwrap();
        let u = &t.units[0];
        let devices: Vec<_> = u.devices.iter().map(|d| (d.first, d.last, d.all, d.alias)).collect();
        assert_eq!(
            devices,
            [
                (0, 0xFFFF, true, None),
                (0x0008, 0x0008, false, None),
                (0x0100, 0x0107, false, None),
                (0x0200, 0x0200, false, Some(0x0500)),
                (0x0300, 0x03FF, false, Some(0x00A5)),
                (0x0018, 0x0018, false, None),
                (0x0400, 0x040F, false, None),
            ]
        );
        assert_eq!(u.devices[1].setting, 0xD7);
        assert_eq!(u.devices[5].extended, 0x1234_5678);
        assert_eq!(u.devices[6].extended, 1);
        assert_eq!(u.special.len(), 2);
        assert_eq!(u.special[1].variety, VARIETY_HPET);
        assert_eq!(u.named.len(), 2);
        assert_eq!(&u.named[0].hid, b"AMDI0020");
        assert_eq!((u.named[0].source, u.named[0].uid_format, &u.named[0].uid[..]), (0x00A5, 2, &b"UART0"[..]));
        assert_eq!((u.named[1].source, u.named[1].uid_format, &u.named[1].uid[..]), (0x00A6, 1, &[3, 0, 0, 0][..]));
        // Aliases: requests carry the alias.
        assert_eq!(t.effective_sid(0, 0x0200), 0x0500);
        assert_eq!(t.effective_sid(0, 0x0321), 0x00A5);
        assert_eq!(t.effective_sid(0, 0x0008), 0x0008);
        // Named by no entry of its own: the unit that takes every device.
        assert_eq!(t.units_for(0, 0x1234), [0]);
    }

    #[test]
    fn a_unit_that_names_a_device_wins_over_one_that_takes_all() {
        let all = block(0x10, 0x1000_0000, 0, &[0x01, 0, 0, 0]);
        let one = block(0x10, 0x2000_0000, 0, &[0x02, 0x08, 0x00, 0]);
        let t = parse(&table(0, &[all, one])).unwrap();
        assert_eq!(t.units_for(0, 0x0008), [1]);
        assert_eq!(t.units_for(0, 0x0010), [0]);
    }

    #[test]
    fn reads_reserved_memory() {
        let alias = block(0x10, 0xFED8_0000, 0, &[0x42, 0x00, 0x02, 0, 0, 0x10, 0x00, 0]);
        let blocks = [
            alias,
            ivmd(IVMD_ALL, IVMD_UNITY | IVMD_READ, 0x99, 0x99, 0x1000, 0x2000),
            ivmd(IVMD_SELECT, IVMD_EXCLUSION, 0x0010, 0, 0x8000, 0x1000),
            ivmd(IVMD_RANGE, IVMD_READ | IVMD_WRITE, 0x0100, 0x0102, 0xA000, 0x1000),
        ];
        let t = parse(&table(1, &blocks)).unwrap();
        let [all, one, range] = t.reserved[..] else { panic!("{:?}", t.reserved) };
        assert!(all.applies(0) && all.applies(u16::MAX) && all.confines());
        assert_eq!(all.range(), Some(0x1000..0x3000));
        assert_eq!(t.reserved_sources(&all).len(), 1 << 16);
        assert!(one.applies(0x0010) && !one.applies(0x0011) && one.confines());
        // Device 02:00.0 asks under 00:02.0's id: its memory too.
        assert_eq!(t.reserved_sources(&one), [0x0010, 0x0200]);
        assert!(range.applies(0x0102) && !range.applies(0x0103) && !range.confines());
        assert_eq!(t.reserved_sources(&range), [0x0100, 0x0101, 0x0102]);
    }

    /// A region that is not whole pages is kept, to keep its devices the
    /// host's: the table is read whatever it says.
    #[test]
    fn reserved_memory_is_whole_pages() {
        for (base, length) in [(0x1800, 0x1000), (0x1000, 0x800), (0x1000, 0), (u64::MAX - 0xFFF, 0x2000)] {
            let t = parse(&table(0, &[ivmd(IVMD_ALL, IVMD_UNITY, 0, 0, base, length)])).unwrap();
            assert_eq!(t.reserved[0].range(), None, "{base:#x}+{length:#x}");
        }
    }

    #[test]
    fn refuses_what_is_not_a_table() {
        assert_eq!(parse(b"DMAR"), Err(IvrsError::NotIvrs));
        let good = table(1, &[block(0x10, 0x1000, 0, &qemu_entries())]);
        let mut t = good.clone();
        t[0] = b'X';
        assert_eq!(parse(&t), Err(IvrsError::NotIvrs));
        // A block longer than the table, one too short for its type, an
        // IVMD cut short.
        let mut t = good.clone();
        t[50] = 0xFF;
        assert_eq!(parse(&t), Err(IvrsError::Truncated));
        assert_eq!(
            parse(&table(0, &[vec![0x11, 0, 24, 0].into_iter().chain([0; 20]).collect()])),
            Err(IvrsError::Truncated)
        );
        assert_eq!(parse(&table(0, &[vec![0x20, 0, 8, 0, 0, 0, 0, 0]])), Err(IvrsError::Truncated));
        // Entries: a range not closed, closed by another entry, closed
        // without being opened, backwards, cut short, of unknown size.
        for (entries, error) in [
            (&[0x03, 0, 1, 0][..], IvrsError::Truncated),
            (&[0x03, 0, 1, 0, 0x02, 8, 0, 0], IvrsError::Malformed),
            (&[0x04, 0, 1, 0], IvrsError::Malformed),
            (&[0x03, 0, 2, 0, 0x04, 0, 1, 0], IvrsError::Malformed),
            (&[0x02, 0, 1], IvrsError::Truncated),
            (&[0xF0, 0, 1, 0], IvrsError::Truncated),
            (&[0xC1, 0, 1, 0], IvrsError::Malformed),
        ] {
            assert_eq!(parse(&table(0, &[block(0x10, 0x1000, 0, entries)])), Err(error), "{entries:?}");
        }
        // An IVMD's range of devices, backwards.
        let backwards = ivmd(IVMD_RANGE, IVMD_UNITY, 0x0102, 0x0100, 0x1000, 0x1000);
        assert_eq!(parse(&table(0, &[backwards])), Err(IvrsError::Malformed));
    }
}
