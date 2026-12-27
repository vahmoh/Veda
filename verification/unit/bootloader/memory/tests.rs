// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bootloader::memory`.

use std::vec;
use std::vec::Vec;

use MemoryKind::{
    AcpiNvs, AcpiReclaimable, BootData, FirmwareLeftovers, Initrd, Kernel, LoaderReclaimable, Mmio, Reserved, Unusable,
    Usable,
};

use super::*;

const WB: u64 = 0xF;

/// The bytes of a map of `ranges` (type, first page, pages, attributes),
/// `stride` bytes for each.
fn map(ranges: &[(u32, u64, u64, u64)], stride: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    for &(ty, page, pages, attributes) in ranges {
        let mut descriptor = Vec::new();
        // The type's padding, and what follows the specification's
        // fields, hold anything.
        descriptor.extend(ty.to_le_bytes());
        descriptor.extend([0xAA; 4]);
        for field in [page * PAGE, 0, pages, attributes] {
            descriptor.extend(field.to_le_bytes());
        }
        descriptor.resize(stride, 0xEE);
        bytes.extend(descriptor);
    }
    bytes
}

fn allocations(list: &[(u64, u64, MemoryKind)]) -> Allocations {
    let mut allocations = Allocations::new();
    for &(page, pages, kind) in list {
        allocations.add(page * PAGE, pages, kind).unwrap();
    }
    allocations
}

/// What the kernel is told of `ranges` with the allocations `held`, in
/// pages: where each region starts, its pages, its kind.
fn told(
    ranges: &[(u32, u64, u64, u64)],
    held: &[(u64, u64, MemoryKind)],
    has_asked: bool,
) -> Vec<(u64, u64, MemoryKind)> {
    let bytes = map(ranges, 48);
    let mut out = room(ranges.len() + 2 * held.len());
    let map = FirmwareMap::new(&bytes, 48).unwrap();
    let regions = map.regions(&mut allocations(held), has_asked, &mut out);
    regions.iter().map(|r| (r.base / PAGE, r.pages, r.kind)).collect()
}

fn room(regions: usize) -> Vec<MemoryRegion> {
    vec![MemoryRegion { base: 0, pages: 0, kind: Reserved }; regions]
}

#[test]
fn the_kernel_is_told_what_each_type_of_memory_is_to_it() {
    let ranges: Vec<_> = (0..=15).map(|ty| (ty, u64::from(ty) * 10, 4, WB)).collect();
    let kinds: Vec<MemoryKind> = told(&ranges, &[], false).iter().map(|r| r.2).collect();
    assert_eq!(
        kinds,
        [
            Reserved,          // reserved
            LoaderReclaimable, // the loader's code
            LoaderReclaimable, // the loader's data
            Usable,            // boot services' code
            Usable,            // boot services' data
            Reserved,          // runtime services' code
            Reserved,          // runtime services' data
            Usable,            // free
            Unusable,          // with errors
            AcpiReclaimable,   // ACPI's tables
            AcpiNvs,           // ACPI's storage
            Mmio,              // devices' registers
            Mmio,              // devices' ports
            Reserved,          // Itanium's firmware
            Reserved,          // persistent
            Reserved,          // of a later specification
        ]
    );
}

#[test]
fn what_the_firmware_used_is_told_apart_once_a_password_was_typed() {
    let ranges = [
        (mt::CONVENTIONAL, 0, 10, WB),
        (mt::BOOT_SERVICES_CODE, 10, 10, WB),
        (mt::BOOT_SERVICES_DATA, 20, 10, WB),
        (mt::LOADER_CODE, 30, 10, WB),
        (mt::LOADER_DATA, 40, 10, WB),
    ];
    assert_eq!(told(&ranges, &[], false), [(0, 30, Usable), (30, 20, LoaderReclaimable)]);
    assert_eq!(told(&ranges, &[], true), [(0, 10, Usable), (10, 20, FirmwareLeftovers), (30, 20, LoaderReclaimable)]);
}

#[test]
fn regions_are_in_order_and_neighbours_of_a_kind_are_one() {
    let ranges = [
        (mt::CONVENTIONAL, 100, 20, WB),
        (mt::MMIO, 500, 1, 0),
        (mt::BOOT_SERVICES_DATA, 80, 20, WB),
        // No pages: some firmware lists such.
        (mt::RESERVED, 90, 0, WB),
        (mt::CONVENTIONAL, 0, 50, WB),
        // A gap before it, and another kind after it.
        (mt::BOOT_SERVICES_CODE, 60, 10, WB),
        (mt::ACPI_RECLAIM, 70, 10, WB),
    ];
    assert_eq!(
        told(&ranges, &[], false),
        [(0, 50, Usable), (60, 10, Usable), (70, 10, AcpiReclaimable), (80, 40, Usable), (500, 1, Mmio)]
    );
    assert_eq!(told(&[], &[], false), []);
}

#[test]
fn what_the_loader_leaves_for_the_kernel_is_told_apart_from_its_other_data() {
    let data = [(mt::LOADER_DATA, 100, 100, WB)];
    // In the middle; at both ends; all of it.
    assert_eq!(
        told(&data, &[(120, 10, Kernel)], false),
        [(100, 20, LoaderReclaimable), (120, 10, Kernel), (130, 70, LoaderReclaimable)]
    );
    assert_eq!(
        told(&data, &[(190, 10, Initrd), (100, 5, Kernel)], false),
        [(100, 5, Kernel), (105, 85, LoaderReclaimable), (190, 10, Initrd)]
    );
    assert_eq!(told(&data, &[(100, 100, Initrd)], false), [(100, 100, Initrd)]);
    // Side by side, whatever order they were made in: of two kinds, and of
    // the same.
    assert_eq!(
        told(&data, &[(150, 10, BootData), (130, 10, Kernel), (140, 10, BootData)], false),
        [(100, 30, LoaderReclaimable), (130, 10, Kernel), (140, 20, BootData), (160, 40, LoaderReclaimable)]
    );
}

#[test]
fn an_allocation_may_lie_across_descriptors() {
    // Firmware joins and splits its ranges as it likes.
    let split = [(mt::LOADER_DATA, 110, 90, WB), (mt::LOADER_DATA, 100, 10, WB)];
    assert_eq!(
        told(&split, &[(105, 10, Kernel)], false),
        [(100, 5, LoaderReclaimable), (105, 10, Kernel), (115, 85, LoaderReclaimable)]
    );
    // Only loader data holds allocations: nothing else is taken for one.
    let code = [(mt::LOADER_CODE, 100, 10, WB), (mt::CONVENTIONAL, 110, 10, WB)];
    assert_eq!(told(&code, &[(105, 10, Kernel)], false), [(100, 10, LoaderReclaimable), (110, 10, Usable)]);
}

#[test]
fn allocations_that_follow_one_another_take_one_place() {
    let mut list = Allocations::new();
    // More page tables than there are places.
    for page in 0..2 * MOST_ALLOCATIONS as u64 {
        assert_eq!(list.add(page * PAGE, 1, BootData), Ok(()));
    }
    assert_eq!(list.count, 1);
    // Apart, or of another kind, each takes one: until there are no more.
    for i in 1..MOST_ALLOCATIONS as u64 {
        assert_eq!(list.add((1000 + i) * PAGE, 1, if i % 2 == 0 { Kernel } else { Initrd }), Ok(()));
    }
    assert!(list.add(5000 * PAGE, 1, Kernel).is_err());
    // The last still grows.
    let last = 1000 + MOST_ALLOCATIONS as u64;
    assert_eq!(list.add(last * PAGE, 1, Initrd), Ok(()));
}

#[test]
fn descriptors_are_as_far_apart_as_the_firmware_says() {
    let ranges =
        [(mt::CONVENTIONAL, 0, 10, WB), (mt::ACPI_NVS, 10, 10, WB), (mt::MMIO, 1 << 20, 4, 0), (mt::MMIO, 50, 1, 0)];
    for stride in [40, 48, 56, 64, 100, 128] {
        let mut bytes = map(&ranges, stride);
        let mut out = room(4);
        let map = FirmwareMap::new(&bytes, stride).unwrap();
        assert_eq!(map.regions(&mut Allocations::new(), false, &mut out).len(), 4, "{stride}");
        assert_eq!(map.end(), 20 * PAGE);
        // Part of a descriptor is none.
        bytes.pop();
        let map = FirmwareMap::new(&bytes, stride).unwrap();
        assert_eq!(map.regions(&mut Allocations::new(), false, &mut out).len(), 3, "{stride}");
    }
    // Descriptors that are too short to be any.
    for stride in 0..DESCRIPTOR {
        assert!(FirmwareMap::new(&[0; 400], stride).is_none(), "{stride}");
    }
}

#[test]
fn the_direct_map_holds_what_can_be_cached_and_ends_with_the_ram() {
    let ranges = [
        (mt::CONVENTIONAL, 0, 10, WB),
        (mt::LOADER_DATA, 10, 10, 8),
        // The firmware's flash, which is device memory.
        (mt::RESERVED, 20, 10, 1),
        (mt::ACPI_NVS, 30, 5, WB),
        (mt::BOOT_SERVICES_DATA, 40, 5, WB),
        (mt::CONVENTIONAL, 45, 5, WB),
        (mt::RESERVED, 60, 5, WB),
        (mt::MMIO, 100, 5, 1),
    ];
    let bytes = map(&ranges, 48);
    let map = FirmwareMap::new(&bytes, 48).unwrap();
    let pages: Vec<_> = map.cacheable().map(|(start, end)| (start / PAGE, end / PAGE)).collect();
    assert_eq!(pages, [(0, 20), (30, 35), (40, 50), (60, 65)]);
    assert_eq!(map.end(), 50 * PAGE);
    let nothing = FirmwareMap::new(&[], 48).unwrap();
    assert_eq!((nothing.end(), nothing.cacheable().count()), (0, 0));
}

/// Bytes that look random, the same in every run.
fn random(seed: u64) -> impl FnMut() -> u64 {
    let mut state = seed;
    move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    }
}

#[test]
fn every_page_is_told_as_what_it_is() {
    const PAGES: u64 = 400;
    let mut next = random(0x9E37_79B9_7F4A_7C15);
    for _ in 0..2000 {
        // Memory in ranges of any type, some of it in none; allocations in
        // some of the loader's data.
        let (mut ranges, mut held) = (Vec::new(), Vec::new());
        let mut expected = [None; PAGES as usize];
        let has_asked = next().is_multiple_of(2);
        let mut at = 0;
        while at < PAGES {
            let pages = (1 + next() % 40).min(PAGES - at);
            let ty = (next() % 18) as u32;
            // One in four is the loader's; the last type is no memory.
            let ty = if next().is_multiple_of(4) { mt::LOADER_DATA } else { ty };
            if ty < 17 {
                ranges.push((ty, at, pages, WB));
                expected[at as usize..(at + pages) as usize].fill(Some(kind_of(ty, has_asked)));
            }
            let mut page = at;
            while ty == mt::LOADER_DATA && page < at + pages {
                let some = (1 + next() % 10).min(at + pages - page);
                if next().is_multiple_of(2) {
                    let kind = [Kernel, Initrd, BootData][(next() % 3) as usize];
                    held.push((page, some, kind));
                    expected[page as usize..(page + some) as usize].fill(Some(kind));
                }
                page += some;
            }
            at += pages;
        }
        // In any order.
        for i in (1..ranges.len()).rev() {
            ranges.swap(i, next() as usize % (i + 1));
        }
        for i in (1..held.len()).rev() {
            held.swap(i, next() as usize % (i + 1));
        }

        let regions = told(&ranges, &held, has_asked);
        let mut found = [None; PAGES as usize];
        for &(base, pages, kind) in &regions {
            found[base as usize..(base + pages) as usize].fill(Some(kind));
        }
        assert_eq!(found, expected);
        for pair in regions.windows(2) {
            let ((base, pages, kind), (next, _, other)) = (pair[0], pair[1]);
            assert!(base + pages < next || (base + pages == next && kind != other), "{pair:?}");
        }
    }
}

#[test]
fn nothing_firmware_says_makes_this_code_panic() {
    let mut next = random(0x2545_F491_4F6C_DD1D);
    for _ in 0..20_000 {
        let bytes: Vec<u8> = (0..next() % 400).map(|_| next() as u8).collect();
        let stride = 40 + (next() % 24) as usize;
        let map = FirmwareMap::new(&bytes, stride).unwrap();
        // Too little room as well.
        let mut out = room((next() % 12) as usize);
        let held = [(next() % (1 << 40), next() % (1 << 20), Kernel), (next() % (1 << 40), 1, Initrd)];
        let told = map.regions(&mut allocations(&held), next().is_multiple_of(2), &mut out);
        assert!(told.is_sorted_by_key(|region| region.base));
        let _ = (map.end(), map.cacheable().count());
    }
}
