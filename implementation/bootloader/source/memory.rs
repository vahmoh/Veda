// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The firmware's memory map ([`FirmwareMap`]), and what the kernel is told
//! of it: [`FirmwareMap::regions`] makes the regions of
//! [`bootinfo::MemoryMap`], with what the loader leaves in memory for the
//! kernel ([`Allocations`]) told apart from what the kernel can take.

use bootinfo::{MemoryKind, MemoryRegion};

const PAGE: u64 = MemoryRegion::PAGE_SIZE;

/// UEFI memory types (`EFI_MEMORY_TYPE`).
pub mod memory_type {
    pub const RESERVED: u32 = 0;
    pub const LOADER_CODE: u32 = 1;
    pub const LOADER_DATA: u32 = 2;
    pub const BOOT_SERVICES_CODE: u32 = 3;
    pub const BOOT_SERVICES_DATA: u32 = 4;
    pub const CONVENTIONAL: u32 = 7;
    pub const UNUSABLE: u32 = 8;
    pub const ACPI_RECLAIM: u32 = 9;
    pub const ACPI_NVS: u32 = 10;
    pub const MMIO: u32 = 11;
    pub const MMIO_PORT_SPACE: u32 = 12;
}
use memory_type as mt;

/// The bytes of a descriptor (`EFI_MEMORY_DESCRIPTOR`) as the specification
/// has it. Firmware may put more after them.
pub const DESCRIPTOR: usize = 40;

/// In a descriptor's attributes: the memory can be cached write-back.
const WRITE_BACK: u64 = 1 << 3;

/// The most allocations the kernel is told of.
pub const MOST_ALLOCATIONS: usize = 256;

/// What the loader leaves in memory for the kernel, and where.
///
/// Everything is allocated as ordinary loader data and told apart here,
/// not with the OS-defined memory types the UEFI specification allows:
/// some firmware mishandles those (VirtualBox's indexes a table with them
/// and crashes).
pub struct Allocations {
    /// Where each starts, its pages, and what it holds.
    list: [(u64, u64, MemoryKind); MOST_ALLOCATIONS],
    count: usize,
}

impl Allocations {
    pub const fn new() -> Allocations {
        Allocations { list: [(0, 0, MemoryKind::Reserved); MOST_ALLOCATIONS], count: 0 }
    }

    /// `pages` pages from `base` on hold `kind`.
    pub fn add(&mut self, base: u64, pages: u64, kind: MemoryKind) -> Result<(), &'static str> {
        // Extend the last one when this one follows it.
        if let Some(last) = self.list[..self.count].last_mut()
            && last.2 == kind
            && last.0 + last.1 * PAGE == base
        {
            last.1 += pages;
            return Ok(());
        }
        *self.list.get_mut(self.count).ok_or("too many boot allocations")? = (base, pages, kind);
        self.count += 1;
        Ok(())
    }
}

impl Default for Allocations {
    fn default() -> Allocations {
        Allocations::new()
    }
}

/// A range of the firmware's memory map.
struct Range {
    /// Its type ([`memory_type`]).
    ty: u32,
    start: u64,
    end: u64,
    attributes: u64,
}

/// The firmware's memory map, as `GetMemoryMap` gives it: in any order.
pub struct FirmwareMap<'a> {
    bytes: &'a [u8],
    /// The bytes from one descriptor to the next.
    stride: usize,
}

impl<'a> FirmwareMap<'a> {
    /// The map `bytes`, whose descriptors are `stride` bytes apart; `None`
    /// if those are no descriptors.
    pub fn new(bytes: &'a [u8], stride: usize) -> Option<FirmwareMap<'a>> {
        (stride >= DESCRIPTOR).then_some(FirmwareMap { bytes, stride })
    }

    fn ranges(&self) -> impl Iterator<Item = Range> + '_ {
        self.bytes.chunks_exact(self.stride).map(|descriptor| {
            // Of the fields, each in eight bytes: the type, the start, its
            // virtual address, the pages, the attributes.
            let field = |i: usize| descriptor.as_chunks().0.get(i).map_or(0, |bytes| u64::from_le_bytes(*bytes));
            let start = field(1);
            // One that ends beyond all addresses is none.
            let end = field(3).checked_mul(PAGE).and_then(|size| start.checked_add(size)).unwrap_or(start);
            Range { ty: field(0) as u32, start, end, attributes: field(4) }
        })
    }

    /// The end of all RAM.
    pub fn end(&self) -> u64 {
        let ram = self.ranges().filter(|range| !matches!(range.ty, mt::MMIO | mt::RESERVED));
        ram.map(|range| range.end).max().unwrap_or(0)
    }

    /// The memory that can be cached, for the architectures whose direct
    /// map holds nothing else (a processor may read ahead in what is mapped
    /// as memory): the start and the end of each piece, as long as the map
    /// goes on with the next.
    pub fn cacheable(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        let mut ranges = self.ranges().filter(|range| range.attributes & WRITE_BACK != 0).peekable();
        core::iter::from_fn(move || {
            let Range { start, mut end, .. } = ranges.next()?;
            while let Some(next) = ranges.next_if(|next| next.start == end) {
                end = next.end;
            }
            Some((start, end))
        })
    }

    /// The kernel's memory map, written into `out`: sorted by address, with
    /// neighbours of one kind as one region. Loader data that is none of
    /// `allocations` is the kernel's to take, as is what the firmware used
    /// for itself. `has_asked` says that a password was typed, which may
    /// still be in the latter.
    ///
    /// `out` needs room for the firmware's descriptors and two regions more
    /// for each allocation. What does not fit is left out: the kernel then
    /// leaves that memory alone.
    pub fn regions<'o>(
        &self,
        allocations: &mut Allocations,
        has_asked: bool,
        out: &'o mut [MemoryRegion],
    ) -> &'o [MemoryRegion] {
        let allocations = &mut allocations.list[..allocations.count];
        allocations.sort_unstable_by_key(|&(base, ..)| base);
        let mut count = 0;
        let mut push = |start: u64, end: u64, kind: MemoryKind| {
            if end > start
                && let Some(slot) = out.get_mut(count)
            {
                *slot = MemoryRegion { base: start, pages: (end - start) / PAGE, kind };
                count += 1;
            }
        };
        for range in self.ranges() {
            let kind = kind_of(range.ty, has_asked);
            let mut at = range.start;
            if range.ty == mt::LOADER_DATA {
                for &(base, pages, holds) in allocations.iter() {
                    let (start, end) = (base.max(at), (base + pages * PAGE).min(range.end));
                    if start < end {
                        push(at, start, kind);
                        push(start, end, holds);
                        at = end;
                    }
                }
            }
            push(at, range.end, kind);
        }

        let regions = &mut out[..count];
        regions.sort_unstable_by_key(|region| region.base);
        let mut merged = 0;
        for i in 0..count {
            let region = regions[i];
            match regions[..merged].last_mut() {
                Some(last) if last.kind == region.kind && last.end() == region.base => last.pages += region.pages,
                _ => {
                    regions[merged] = region;
                    merged += 1;
                }
            }
        }
        &out[..merged]
    }
}

/// What memory of the firmware's type `ty` is to the kernel.
fn kind_of(ty: u32, has_asked: bool) -> MemoryKind {
    match ty {
        mt::BOOT_SERVICES_CODE | mt::BOOT_SERVICES_DATA if has_asked => MemoryKind::FirmwareLeftovers,
        mt::CONVENTIONAL | mt::BOOT_SERVICES_CODE | mt::BOOT_SERVICES_DATA => MemoryKind::Usable,
        mt::LOADER_CODE | mt::LOADER_DATA => MemoryKind::LoaderReclaimable,
        mt::ACPI_RECLAIM => MemoryKind::AcpiReclaimable,
        mt::ACPI_NVS => MemoryKind::AcpiNvs,
        mt::MMIO | mt::MMIO_PORT_SPACE => MemoryKind::Mmio,
        mt::UNUSABLE => MemoryKind::Unusable,
        _ => MemoryKind::Reserved,
    }
}

#[cfg(test)]
#[path = "../../../verification/unit/bootloader/memory/tests.rs"]
mod tests;
