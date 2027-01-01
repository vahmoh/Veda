// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The heterogeneous memory attribute table (HMAT), which measures the way to each memory.

use crate::foundation::bits::{bits, enumeration};
use crate::foundation::list::List;
use crate::foundation::record::record;
use crate::foundation::variant::{Frame, tagged};
use crate::table::system::header::Description;

const UNREPORTED_ENTRY: u16 = 0;
const UNREACHABLE_ENTRY: u16 = u16::MAX;
const LAST_REVISION_IN_TENTHS: u8 = 1;
const PICOSECONDS_PER_TENTH_OF_A_NANOSECOND: u64 = 100;
const TENTHS: u64 = 10;

record! {
    pub struct MemoryAttributes<'data> {
        _: 4,
        structures: List<'data, AttributeStructure<'data>>,
    }
}

impl<'data> Description<'data> for MemoryAttributes<'data> {
    const SIGNATURE: [u8; 4] = *b"HMAT";
    const REVISION: u8 = 2;
}

tagged! {
    pub enum AttributeStructure<'data> in Frame<u16, 2, u32> {
        Proximity(ProximityAttributes) = 0,
        Locality(LocalityAttributes<'data>) = 1,
        Cache(MemorySideCache<'data>) = 2,
    }
}

record! {
    pub struct ProximityAttributes {
        _: 8,
        flags: ProximityFlags,
        _: 2,
        initiator: u32,
        memory: u32,
        _: 4,
        address: u64,
        length: u64,
    }
}

bits! {
    pub struct ProximityFlags: u16 {
        has_initiator: bool = 0,
        has_memory: bool = 1,
        is_reserved: bool = 2,
    }
}

record! {
    pub struct LocalityAttributes<'data> {
        _: 8,
        flags: LocalityFlags,
        measure: LocalityMeasure,
        minimum_transfer_exponent: u8,
        _: 1,
        let initiator_count: u32 = initiators,
        let target_count: u32 = targets,
        _: 4,
        base_unit: u64,
        initiators: List<'data, u32>[initiator_count],
        targets: List<'data, u32>[target_count],
        entries: List<'data, u16>[(initiator_count.saturating_mul(target_count))],
    }
}

impl LocalityAttributes<'_> {
    #[must_use]
    pub fn value(&self, revision: u8, initiator: u32, target: u32) -> LocalityValue {
        let row = find(&self.initiators, initiator);
        let column = find(&self.targets, target);
        let entry = row.zip(column).and_then(|(row, column)| {
            let start = row.saturating_mul(self.targets.iter().count());
            self.entries.iter().nth(start.saturating_add(column))
        });
        let entry = entry.and_then(Result::ok).unwrap_or(UNREPORTED_ENTRY);
        let value = self.measure.value(self.base_unit, entry);
        if revision <= LAST_REVISION_IN_TENTHS {
            value.in_tenths()
        } else {
            value
        }
    }
}

fn find(domains: &List<'_, u32>, domain: u32) -> Option<usize> {
    domains.iter().position(|listed| listed == Ok(domain))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LocalityValue {
    Unreported,
    Unreachable,
    Latency { picoseconds: u64 },
    Bandwidth { megabytes_per_second: u64 },
}

impl LocalityValue {
    const fn in_tenths(self) -> Self {
        match self {
            Self::Latency { picoseconds } => Self::Latency {
                picoseconds: picoseconds.saturating_mul(PICOSECONDS_PER_TENTH_OF_A_NANOSECOND),
            },
            Self::Bandwidth {
                megabytes_per_second,
            } => Self::Bandwidth {
                megabytes_per_second: megabytes_per_second.div_ceil(TENTHS),
            },
            Self::Unreported | Self::Unreachable => self,
        }
    }
}

bits! {
    pub struct LocalityFlags: u8 {
        hierarchy: MemoryHierarchy = 0..=3,
        has_minimum_transfer: bool = 4,
        is_random: bool = 5,
    }
}

enumeration! {
    pub enum MemoryHierarchy: u8 {
        Memory = 0,
        FirstCache = 1,
        SecondCache = 2,
        ThirdCache = 3,
    }
}

enumeration! {
    pub enum LocalityMeasure: u8 {
        AccessLatency = 0,
        ReadLatency = 1,
        WriteLatency = 2,
        AccessBandwidth = 3,
        ReadBandwidth = 4,
        WriteBandwidth = 5,
    }
}

impl LocalityMeasure {
    #[must_use]
    pub fn value(self, base_unit: u64, entry: u16) -> LocalityValue {
        let amount = base_unit.saturating_mul(entry.into());
        match (entry, self) {
            (UNREACHABLE_ENTRY, _) => LocalityValue::Unreachable,
            (UNREPORTED_ENTRY, _) | (_, Self::Unknown(_)) => LocalityValue::Unreported,
            (_, Self::AccessLatency | Self::ReadLatency | Self::WriteLatency) => {
                LocalityValue::Latency {
                    picoseconds: amount,
                }
            }
            (_, Self::AccessBandwidth | Self::ReadBandwidth | Self::WriteBandwidth) => {
                LocalityValue::Bandwidth {
                    megabytes_per_second: amount,
                }
            }
        }
    }
}

record! {
    pub struct MemorySideCache<'data> {
        _: 8,
        memory: u32,
        _: 4,
        size: u64,
        attributes: MemorySideCacheAttributes,
        addressing: MemorySideCacheAddressing,
        let count: u16 = handles,
        handles: List<'data, u16>[count],
    }
}

bits! {
    pub struct MemorySideCacheAttributes: u32 {
        level_count: u8 = 0..=3,
        level: u8 = 4..=7,
        associativity: MemorySideCacheAssociativity = 8..=11,
        write_policy: MemorySideCacheWritePolicy = 12..=15,
        line_size: u16 = 16..=31,
    }
}

enumeration! {
    pub enum MemorySideCacheAssociativity: u8 {
        None = 0,
        DirectMapped = 1,
        ComplexIndexing = 2,
    }
}

enumeration! {
    pub enum MemorySideCacheWritePolicy: u8 {
        None = 0,
        WriteBack = 1,
        WriteThrough = 2,
    }
}

enumeration! {
    pub enum MemorySideCacheAddressing: u16 {
        Unspecified = 0,
        ExtendedLinear = 1,
    }
}
