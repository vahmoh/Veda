// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `disks::layout`.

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
    let added: Vec<_> = changed.partitions()[4..].iter().map(|p| (Kind::of(&p.type_guid), p.name.clone())).collect();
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
    assert!(matches!(whole_disk(512, 6 * GIB / SECTOR, PAYLOAD, Guid::random([5; 16])), Err(PlanError::NoRoom { .. })));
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
