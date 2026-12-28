// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `installer::survey`.

use disks::gpt::NewPartition;
use disks::kinds;
use disks::memory::Sparse;

use super::*;
use crate::fat::Item;

pub const NEEDS: Needs = Needs { system: 600 * MIB, esp: MIB };

fn guid(n: u8) -> Guid {
    Guid::random([n; 16])
}

pub const BASIC_DATA: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
pub const MSR: &str = "e3c9e316-0b5c-4db8-817d-f92df00215ae";
pub const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";

/// A disk of `gib` GiB with a table of `partitions`: each a type, a
/// name, and its first MiB and size in MiB.
pub fn disk_with(gib: u64, partitions: &[(Guid, &str, u64, u64)]) -> Sparse {
    let mut disk = Sparse::new(512, gib * GIB / 512);
    let mut table = Table::new(512, disk.sectors(), guid(0xD0)).unwrap();
    for (i, &(type_guid, name, first, size)) in partitions.iter().enumerate() {
        let span = Span { first: first * 2048, last: (first + size) * 2048 - 1 };
        table.add(&NewPartition { type_guid, guid: guid(i as u8 + 1), span, name }).unwrap();
    }
    disk.write(0, &disks::gpt::protective_mbr(512, disk.sectors())).unwrap();
    table.write(&mut disk).unwrap();
    disk
}

/// Writes `magic` at byte `offset` of the partition starting at MiB
/// `first`, as its file system would.
pub fn mark(disk: &mut Sparse, first: u64, offset: usize, magic: &[u8]) {
    let mut head = vec![0u8; 8192];
    disk.read(first * 2048, &mut head).unwrap();
    head[offset..offset + magic.len()].copy_from_slice(magic);
    disk.write(first * 2048, &head).unwrap();
}

/// A PC with Windows: its EFI system partition with its loader, the
/// space it reserves, its volume, its recovery partition, and `free`
/// GiB that Windows' disk management shrank its volume by.
pub fn windows_pc(gib: u64, free: u64) -> Sparse {
    let c = (gib - free) * 1024 - 117 - 700;
    let mut disk = disk_with(
        gib,
        &[
            (kinds::EFI_SYSTEM, "EFI system partition", 1, 100),
            (Guid::parse(MSR).unwrap(), "Microsoft reserved partition", 101, 16),
            (Guid::parse(BASIC_DATA).unwrap(), "Basic data partition", 117, c),
            (Guid::parse("de94bba4-06d1-4d40-a16a-bfd50179d6ac").unwrap(), "", gib * 1024 - 700, 650),
        ],
    );
    let esp = Span { first: 2048, last: 101 * 2048 - 1 };
    let loader = vec![0x4D; 1_800_000];
    let theirs = [
        Item { path: "EFI/Microsoft/Boot/bootmgfw.efi", data: &loader },
        Item { path: "EFI/Boot/bootx64.efi", data: &loader },
    ];
    fat::make(&mut disk, esp, "SYSTEM", 0xA1B2_C3D4, &theirs, &mut |_| true).unwrap();
    mark(&mut disk, 117, 3, b"NTFS    ");
    mark(&mut disk, gib * 1024 - 700, 3, b"NTFS    ");
    disk
}

#[test]
fn a_windows_pc_with_room_takes_veda_beside_it() {
    let mut disk = windows_pc(256, 60);
    disk.forget();
    let survey = survey(&mut disk, &NEEDS);
    assert!(disk.written().is_empty(), "a survey writes nothing");
    let d = &survey.disk;
    assert_eq!(d.table, Divided::Gpt);
    assert_eq!(d.size, 256 * GIB);
    let labels: Vec<&str> = d.parts.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(
        labels,
        ["EFI system partition", "Windows (system)", "Windows (NTFS)", "Free space", "Windows (system)", "Free space"]
    );
    assert_eq!(d.systems, ["Windows"]);
    assert!(!d.bitlocker);
    // The room is the space Windows gave up; the 49 MiB after its
    // recovery partition are too little to count.
    let room = d.beside.expect("there is room");
    assert_eq!(room.most, 60 * GIB);
    assert_eq!(room.least, layout::least(NEEDS.system));
    assert_eq!(d.beside_why, "");
    assert!(d.whole);
    assert!(!d.renew);
    assert_eq!(d.renew_why, "");

    // The same disk gives the same token; any change to it another.
    let again = super::survey(&mut disk, &NEEDS);
    assert_eq!(again.disk.token, d.token);
    let mut table = Table::open_to_change(&mut disk).unwrap();
    let free = table.free(2048)[0];
    table
        .add(&NewPartition {
            type_guid: Guid::parse(LINUX).unwrap(),
            guid: guid(0x77),
            span: Span { first: free.first, last: free.first + 2047 },
            name: "new",
        })
        .unwrap();
    table.write(&mut disk).unwrap();
    assert_ne!(super::survey(&mut disk, &NEEDS).disk.token, d.token);
}

#[test]
fn what_stands_in_the_way_is_said_in_words() {
    // Windows fills the disk: the commonest case of all.
    let mut disk = windows_pc(256, 0);
    let d = survey(&mut disk, &NEEDS).disk;
    assert!(d.beside.is_none());
    assert!(
        d.beside_why.starts_with(
            "Veda needs 6.0 GB of free space in one piece, and the largest this disk has is 49 MB. Make room"
        ),
        "{}",
        d.beside_why
    );
    assert!(d.beside_why.contains("Shrink Volume"));
    assert!(d.whole);

    // Some room, not enough.
    let mut disk = windows_pc(256, 4);
    let d = survey(&mut disk, &NEEDS).disk;
    assert!(d.beside_why.contains("the largest this disk has is 4.0 GB"), "{}", d.beside_why);

    // BitLocker is seen, and Veda still goes beside it.
    let mut disk = windows_pc(256, 60);
    mark(&mut disk, 117, 3, b"-FVE-FS-");
    let d = survey(&mut disk, &NEEDS).disk;
    assert!(d.bitlocker);
    assert_eq!(d.parts[2].label, "Windows, encrypted (BitLocker)");
    assert!(d.beside.is_some());

    // An EFI system partition that is full, and one that is not FAT.
    let mut disk = windows_pc(256, 60);
    let esp = Span { first: 2048, last: 101 * 2048 - 1 };
    let filler = vec![1u8; 9 * 1024 * 1024];
    let names: Vec<String> = (0..9).map(|i| format!("EFI/other/{i}.bin")).collect();
    let fill: Vec<Item> = names.iter().map(|path| Item { path, data: &filler }).collect();
    fat::add(&mut disk, esp, &fill, &mut |_| true).unwrap();
    let d = survey(&mut disk, &Needs { esp: 20 * MIB, ..NEEDS }).disk;
    assert!(
        d.beside_why.starts_with(
            "The EFI system partition, which the computer starts from, has 15 MB free, and Veda's loader needs 20 MB."
        ),
        "{}",
        d.beside_why
    );
    let mut disk = windows_pc(256, 60);
    disk.write(2048, &[0u8; 512]).unwrap();
    let d = survey(&mut disk, &NEEDS).disk;
    assert!(d.beside_why.contains("does not hold a file system Veda can read"), "{}", d.beside_why);
    assert!(d.whole, "the whole disk can still be taken");

    // A disk too small for anything.
    let mut disk = disk_with(4, &[]);
    let d = survey(&mut disk, &NEEDS).disk;
    assert!(!d.whole);
    assert!(d.whole_why.starts_with("The disk is too small for Veda: it has 4.0 GB, and Veda needs 6."));
    assert!(d.beside.is_none());

    // Sectors of 4096 bytes.
    let mut disk = Sparse::new(4096, 64 * GIB / 4096);
    let d = survey(&mut disk, &NEEDS).disk;
    assert!(!d.whole && d.beside.is_none());
    assert!(d.whole_why.contains("sectors are of 4096 bytes"));
}

#[test]
fn linux_disks_are_read_by_what_they_hold() {
    // Ubuntu beside Fedora: the types say Linux, the contents which.
    let linux = Guid::parse(LINUX).unwrap();
    let mut disk = disk_with(
        500,
        &[
            (kinds::EFI_SYSTEM, "EFI System Partition", 1, 512),
            (linux, "", 513, 100 * 1024),
            (linux, "", 513 + 100 * 1024, 100 * 1024),
            (linux, "", 513 + 200 * 1024, 50 * 1024),
            (Guid::parse("0657fd6d-a4ab-43c4-84e5-0933c84b4f4f").unwrap(), "swap", 513 + 250 * 1024, 8 * 1024),
            (Guid::parse(BASIC_DATA).unwrap(), "shared", 513 + 258 * 1024, 20 * 1024),
        ],
    );
    fat::make(&mut disk, Span { first: 2048, last: 513 * 2048 - 1 }, "ESP", 7, &[], &mut |_| true).unwrap();
    mark(&mut disk, 513, 1080, &[0x53, 0xEF]);
    mark(&mut disk, 513 + 100 * 1024, 0, b"LUKS\xBA\xBE");
    let mut block = vec![0u8; 4096];
    block[64..72].copy_from_slice(b"_BHRfS_M");
    disk.write((513 + 200 * 1024) * 2048 + 128, &block).unwrap();
    mark(&mut disk, 513 + 258 * 1024, 3, b"EXFAT   ");
    let d = survey(&mut disk, &NEEDS).disk;
    let labels: Vec<&str> = d.parts.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "EFI system partition",
            "Linux (ext4)",
            "Linux, encrypted (LUKS)",
            "Linux (Btrfs)",
            "Linux (swap)",
            "Shared files (exFAT)",
            "Free space"
        ]
    );
    assert_eq!(d.systems, ["Linux"]);
    assert!(d.beside.is_some());
    assert_eq!(d.parts[0].name, "EFI System Partition");
}

/// A disk Veda cannot say is empty is never shown as one: erasing it
/// then takes what erasing a disk in use does.
#[test]
fn a_disk_not_known_to_be_empty_is_in_use() {
    let in_use = |d: &Disk| d.parts.iter().any(|p| p.owner != Owner::Free);
    // A file system that takes the disk whole and begins 64 KiB in, as
    // Btrfs does: zeros before it.
    let mut disk = Sparse::new(512, 128 * GIB / 512);
    disk.write(65_536 / 512, b"_BHRfS_M".repeat(64).get(..512).unwrap()).unwrap();
    let d = survey(&mut disk, &NEEDS).disk;
    assert_eq!(d.table, Divided::None);
    assert!(in_use(&d) && d.whole, "{:?}", d.parts);
    // The older table's signature, and nothing it lists that is on the
    // disk: a file system's first sector, not a table.
    let mut disk = Sparse::new(512, 128 * GIB / 512);
    let mut first = [0xEBu8; 512];
    first[510..].copy_from_slice(&[0x55, 0xAA]);
    disk.write(0, &first).unwrap();
    let d = survey(&mut disk, &NEEDS).disk;
    assert_eq!(d.table, Divided::Mbr);
    assert!(in_use(&d) && d.whole, "{:?}", d.parts);
    // A GUID partition table both of whose copies are gone, under its
    // protective MBR: its partitions' contents are still there.
    let mut disk = windows_pc(256, 60);
    let last = disk.sectors() - 1;
    disk.write(1, &[0u8; 512]).unwrap();
    disk.write(last, &[0u8; 512]).unwrap();
    let d = survey(&mut disk, &NEEDS).disk;
    assert_eq!(d.table, Divided::Faulty);
    assert!(in_use(&d), "{:?}", d.parts);
}

#[test]
fn disks_without_a_table_veda_changes_are_whole_or_nothing() {
    // New, from the shop.
    let mut disk = Sparse::new(512, 128 * GIB / 512);
    let d = survey(&mut disk, &NEEDS).disk;
    assert_eq!(d.table, Divided::None);
    assert_eq!(d.parts.len(), 1);
    assert_eq!((d.parts[0].owner, d.parts[0].label.as_str()), (Owner::Free, "Empty"));
    assert!(d.whole && d.beside.is_none());
    assert!(d.beside_why.contains("empty"));

    // The older table: a Windows 7 and a Linux.
    let mut first = [0u8; 512];
    first[510..].copy_from_slice(&[0x55, 0xAA]);
    let mut entry = |n: usize, kind: u8, start: u32, count: u32| {
        let e = &mut first[446 + n * 16..][..16];
        e[4] = kind;
        e[8..12].copy_from_slice(&start.to_le_bytes());
        e[12..16].copy_from_slice(&count.to_le_bytes());
    };
    entry(0, 0x07, 2048, 100 * 2048 * 1024);
    entry(1, 0x83, 2048 + 100 * 2048 * 1024, 20 * 2048 * 1024);
    entry(2, 0x82, 2048 + 120 * 2048 * 1024, 2048 * 1024);
    disk.write(0, &first).unwrap();
    mark(&mut disk, 1, 3, b"NTFS    ");
    let d = survey(&mut disk, &NEEDS).disk;
    assert_eq!(d.table, Divided::Mbr);
    let labels: Vec<&str> = d.parts.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(labels, ["Windows (NTFS)", "Linux", "Linux (swap)"]);
    assert_eq!(d.systems, ["Windows", "Linux"]);
    assert!(d.whole && d.beside.is_none());
    assert!(d.beside_why.contains("MBR"));

    // A disk used whole by something: not divided, not empty.
    let mut disk = Sparse::new(512, 128 * GIB / 512);
    disk.write(0, b"LUKS\xBA\xBE".repeat(256).get(..512).unwrap()).unwrap();
    let d = survey(&mut disk, &NEEDS).disk;
    assert_eq!(d.parts[0].label, "In use, not divided");
    assert!(d.whole);

    // A table whose backup copy is gone, as a write of it that the
    // power cut short leaves it: every system goes by the main copy,
    // and so does Veda.
    let mut disk = windows_pc(256, 60);
    let last = disk.sectors() - 1;
    disk.write(last, &[0u8; 512]).unwrap();
    let s = survey(&mut disk, &NEEDS);
    assert_eq!(s.disk.table, Divided::Gpt);
    assert!(s.disk.beside.is_some() && s.table.is_some(), "{}", s.disk.beside_why);

    // A table that the disk's first sector does not protect: read,
    // never changed.
    let mut disk = windows_pc(256, 60);
    disk.write(0, &[0u8; 512]).unwrap();
    let s = survey(&mut disk, &NEEDS);
    assert_eq!(s.disk.table, Divided::Faulty);
    assert_eq!(s.disk.parts.len(), 6, "what it holds is still shown");
    assert!(s.disk.beside.is_none() && s.table.is_none());
    assert!(s.disk.beside_why.contains("can repair it"), "{}", s.disk.beside_why);
    assert!(s.disk.whole);
}

#[test]
fn a_preview_shows_the_disk_as_it_would_be() {
    let mut disk = windows_pc(256, 60);
    let s = survey(&mut disk, &NEEDS);
    disk.forget();
    let parts = preview(&mut disk, &s, Mode::Beside, 40 * GIB, &NEEDS).unwrap();
    assert!(disk.written().is_empty(), "a preview writes nothing");
    let shown: Vec<(&str, u64, bool)> = parts.iter().map(|p| (p.label.as_str(), p.size / MIB, p.new)).collect();
    assert_eq!(
        shown,
        [
            ("EFI system partition", 100, false),
            ("Windows (system)", 16, false),
            ("Windows (NTFS)", 196 * 1024 - 817, false),
            ("Veda", 2048, true),
            ("Veda (home)", 57 * 512, true),
            ("Veda (language models)", 19 * 512, true),
            ("Free space", 20 * 1024, false),
            ("Windows (system)", 650, false),
            ("Free space", 49, false),
        ]
    );
    // Less than the least is the least; more than there is, all of it.
    let least = preview(&mut disk, &s, Mode::Beside, 0, &NEEDS).unwrap();
    assert_eq!(least.iter().filter(|p| p.new).map(|p| p.size).sum::<u64>(), layout::least(NEEDS.system));
    let most = preview(&mut disk, &s, Mode::Beside, u64::MAX, &NEEDS).unwrap();
    assert_eq!(most.iter().filter(|p| p.new).map(|p| p.size).sum::<u64>(), 60 * GIB);

    // The whole disk: nothing of Windows is left.
    let whole = preview(&mut disk, &s, Mode::Whole, 0, &NEEDS).unwrap();
    assert!(whole.iter().all(|p| p.new || p.owner == Owner::Free));
    let labels: Vec<&str> = whole.iter().filter(|p| p.new).map(|p| p.label.as_str()).collect();
    assert_eq!(labels, ["EFI system partition", "Veda", "Veda (home)", "Veda (language models)"]);

    // No Veda is there to install anew.
    let refused = preview(&mut disk, &s, Mode::Renew, 0, &NEEDS).unwrap_err();
    assert_eq!(refused.error, InstallError::Unsuitable);
}
