// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! The memory the firmware keeps for devices, as a PC's says it: the DMAR
//! table's (Intel VT-d's) reserved memory regions, RMRRs, or the IVRS
//! table's (AMD-Vi's) memory definition blocks, IVMDs.

use alloc::vec::Vec;
use core::ops::Range;

use acpi::table::system::directory::Entry;
use iommu::amd64::{dmar, ivrs};
use runtime::println;

use crate::acpi::find;

/// The memory the firmware keeps for devices: each range, with the
/// requester ids of the functions it is for (on segment 0). Of the two
/// tables, the DMAR table's if there is one, as the kernel drives it then.
pub fn reserved_memory(tables: &[Entry<'static>]) -> Vec<(Vec<u16>, Range<u64>)> {
    match find(tables, b"DMAR") {
        Some(t) => rmrrs(t.bytes),
        None => find(tables, b"IVRS").map_or_else(Vec::new, |t| ivmds(t.bytes)),
    }
}

fn rmrrs(table: &[u8]) -> Vec<(Vec<u16>, Range<u64>)> {
    let regions = match dmar::parse(table) {
        Ok(dmar) => dmar.reserved,
        Err(e) => {
            println!("acpi: the DMAR table: {}", e);
            Vec::new()
        }
    };
    regions
        .iter()
        .filter(|r| r.segment == 0)
        .filter_map(|r| {
            let Some(range) = r.range() else {
                // The kernel keeps its devices: they cannot be confined.
                println!(
                    "acpi: the DMAR table reserves {:#x} to {:#x}, which is not whole pages: its devices stay Veda's",
                    r.base, r.limit
                );
                return None;
            };
            Some((r.scopes.iter().filter_map(|s| s.source_id()).collect(), range))
        })
        .collect()
}

/// Only the blocks whose memory devices have to reach where it is (unity or
/// exclusion), as the kernel asks of a domain. A block for every device lists
/// every requester id: the guest of any function it gets then maps the
/// memory.
fn ivmds(table: &[u8]) -> Vec<(Vec<u16>, Range<u64>)> {
    let ivrs = match ivrs::parse(table) {
        Ok(ivrs) => ivrs,
        Err(e) => {
            println!("acpi: the IVRS table: {}", e);
            return Vec::new();
        }
    };
    ivrs.reserved
        .iter()
        .filter(|r| r.confines())
        .filter_map(|r| {
            let Some(range) = r.range() else {
                println!(
                    "acpi: the IVRS table reserves {:#x} bytes at {:#x}, which are not whole pages: its devices stay \
                     Veda's",
                    r.length, r.base
                );
                return None;
            };
            Some((ivrs.reserved_sources(r), range))
        })
        .collect()
}
