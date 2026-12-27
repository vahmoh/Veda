// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The DMAR table: where the firmware says the remapping hardware is, which
//! devices each unit translates, and which memory devices use before the
//! system takes over (Intel VT-d specification, chapter 8).

use alloc::vec::Vec;
use core::ops::Range;

/// The table's flags (VT-d 8.1): the platform supports interrupt
/// remapping.
pub const INTR_REMAP: u8 = 1 << 0;
/// The firmware asks the system not to use x2APIC mode.
pub const X2APIC_OPT_OUT: u8 = 1 << 1;

/// What a device scope names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeKind {
    /// A PCI endpoint.
    Endpoint,
    /// A PCI bridge and every device below it.
    Bridge,
    /// An I/O APIC, by its id.
    IoApic(u8),
    /// An HPET, by its number.
    Hpet(u8),
    /// A device of the ACPI namespace.
    Namespace(u8),
}

/// A device scope: a device, as a start bus and a path of (device,
/// function) hops through bridges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub kind: ScopeKind,
    pub bus: u8,
    pub path: Vec<(u8, u8)>,
}

impl Scope {
    /// The source id (bus, device, function) of a scope whose path has one
    /// hop: the device is on the start bus. Longer paths go through bridges
    /// whose bus numbers only the bridges' configuration says.
    pub fn source_id(&self) -> Option<u16> {
        match self.path.as_slice() {
            [(dev, func)] => Some(((self.bus as u16) << 8) | ((*dev as u16 & 0x1F) << 3) | (*func as u16 & 7)),
            _ => None,
        }
    }

    /// Whether the scope may name device `sid`, as far as the table says:
    /// it names it by itself, or it names something below a bridge, which
    /// is never on the bus its path starts on (a bridge's buses are other
    /// than its own) and may be on any other.
    fn may_name(&self, sid: u16) -> bool {
        if !matches!(self.kind, ScopeKind::Endpoint | ScopeKind::Bridge) {
            return false;
        }
        match self.source_id() {
            Some(named) if named == sid => true,
            Some(_) if self.kind == ScopeKind::Endpoint => false,
            _ => (sid >> 8) as u8 != self.bus,
        }
    }
}

/// A remapping unit (DRHD).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub segment: u16,
    /// Where its registers are.
    pub base: u64,
    /// It translates every device of its segment that no other unit names.
    pub include_all: bool,
    pub scopes: Vec<Scope>,
}

/// Memory that devices use for the firmware (RMRR): it must stay reachable
/// for them as long as the firmware's work may go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reserved {
    pub segment: u16,
    pub base: u64,
    /// The last byte.
    pub limit: u64,
    pub scopes: Vec<Scope>,
}

impl Reserved {
    /// The memory, end exclusive, if it is whole pages (VT-d 8.4). A
    /// firmware's that is not (its base or the byte after its limit not
    /// 4 KiB-aligned, its limit below its base or the last byte there is)
    /// says nothing certain of what its devices use: they cannot be
    /// confined, and stay the host's. The other devices are unaffected, as
    /// Linux has it.
    pub fn range(&self) -> Option<Range<u64>> {
        let end = self.limit.checked_add(1)?;
        (self.base.is_multiple_of(4096) && end > self.base && end.is_multiple_of(4096)).then_some(self.base..end)
    }
}

/// The table, read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dmar {
    /// [`INTR_REMAP`], [`X2APIC_OPT_OUT`].
    pub flags: u8,
    pub units: Vec<Unit>,
    pub reserved: Vec<Reserved>,
}

/// What is wrong with a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmarError {
    NotDmar,
    Truncated,
}

impl core::fmt::Display for DmarError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            DmarError::NotDmar => f.write_str("not a DMAR table"),
            DmarError::Truncated => f.write_str("the table is cut short"),
        }
    }
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut v = [0u8; 8];
    v.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(v)
}

/// The device scopes in `b`.
fn scopes(mut b: &[u8]) -> Result<Vec<Scope>, DmarError> {
    let mut out = Vec::new();
    while b.len() >= 6 {
        let (kind, len) = (b[0], b[1] as usize);
        if len < 6 || len > b.len() || !(len - 6).is_multiple_of(2) {
            return Err(DmarError::Truncated);
        }
        let id = b[4];
        let kind = match kind {
            1 => ScopeKind::Endpoint,
            2 => ScopeKind::Bridge,
            3 => ScopeKind::IoApic(id),
            4 => ScopeKind::Hpet(id),
            5 => ScopeKind::Namespace(id),
            _ => {
                b = &b[len..];
                continue;
            }
        };
        let path = b[6..len].as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect();
        out.push(Scope { kind, bus: b[5], path });
        b = &b[len..];
    }
    Ok(out)
}

/// Reads a DMAR table (all of it, from its header).
pub fn parse(table: &[u8]) -> Result<Dmar, DmarError> {
    if table.len() < 48 || &table[0..4] != b"DMAR" {
        return Err(DmarError::NotDmar);
    }
    let len = (u32::from_le_bytes([table[4], table[5], table[6], table[7]]) as usize).min(table.len());
    let mut dmar = Dmar { flags: table[37], ..Dmar::default() };
    let mut at = 48;
    while at + 4 <= len {
        let kind = u16_at(table, at);
        let size = u16_at(table, at + 2) as usize;
        if size < 4 || at + size > len {
            return Err(DmarError::Truncated);
        }
        let s = &table[at..at + size];
        match kind {
            0 if size >= 16 => dmar.units.push(Unit {
                include_all: s[4] & 1 != 0,
                segment: u16_at(s, 6),
                base: u64_at(s, 8),
                scopes: scopes(&s[16..])?,
            }),
            1 if size >= 24 => dmar.reserved.push(Reserved {
                segment: u16_at(s, 6),
                base: u64_at(s, 8),
                limit: u64_at(s, 16),
                scopes: scopes(&s[24..])?,
            }),
            _ => {}
        }
        at += size;
    }
    Ok(dmar)
}

impl Dmar {
    /// The units that may translate the device with source id `sid` of
    /// `segment`, in the table's order: one of them does. A device that a
    /// scope names by itself has that unit and no other. Any other device
    /// is below a bridge that some unit names, or is of the rest, which
    /// one unit of the segment takes; which of those, only the bridges'
    /// configuration says (the buses below each), and that is neither the
    /// table's to say nor the kernel's to read. So such a device has every
    /// unit that may name it below a bridge, and the one that takes the
    /// rest. What a unit is told of a device whose requests never come to
    /// it changes nothing, so telling all of them the same is telling the
    /// one that matters. None: the device has no unit here.
    pub fn units_for(&self, segment: u16, sid: u16) -> Vec<usize> {
        let units = || self.units.iter().enumerate().filter(|(_, u)| u.segment == segment);
        let named = units().find(|(_, u)| {
            u.scopes
                .iter()
                .any(|s| matches!(s.kind, ScopeKind::Endpoint | ScopeKind::Bridge) && s.source_id() == Some(sid))
        });
        if let Some((i, _)) = named {
            return alloc::vec![i];
        }
        units().filter(|(_, u)| u.include_all || u.scopes.iter().any(|s| s.may_name(sid))).map(|(i, _)| i).collect()
    }

    /// The source id of I/O APIC `id`, if the table names it.
    pub fn ioapic_source(&self, id: u8) -> Option<u16> {
        self.units.iter().flat_map(|u| &u.scopes).find(|s| s.kind == ScopeKind::IoApic(id))?.source_id()
    }
}

#[cfg(test)]
#[path = "../../../../../../verification/unit/libraries/iommu/architectures/amd64/dmar/tests.rs"]
mod tests;
