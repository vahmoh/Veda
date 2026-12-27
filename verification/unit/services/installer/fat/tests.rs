// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The file systems the installer writes, judged by other hands: the
//! `fatfs` crate reads them and makes the ones other systems leave, and
//! the host's `fsck.vfat`, where the host has one, checks them.

use std::io::{self, Read, Seek, SeekFrom, Write};
use std::process::Command;
use std::sync::atomic::AtomicUsize;

use disks::memory::{Memory, Sparse};
use fatfs::{FatType, FileSystem, FormatVolumeOptions, FsOptions};

use super::*;

fn go(_: u64) -> bool {
    true
}

pub(crate) fn bytes(n: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

/// A partition as another hand's code takes one: bytes to seek in.
pub(crate) struct Window<'d, D: Sectors> {
    disk: &'d mut D,
    span: Span,
    at: u64,
}

impl<'d, D: Sectors> Window<'d, D> {
    pub(crate) fn new(disk: &'d mut D, span: Span) -> Window<'d, D> {
        Window { disk, span, at: 0 }
    }

    fn len(&self) -> u64 {
        self.span.sectors() * 512
    }
}

impl<D: Sectors> Read for Window<'_, D> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let length = (buf.len() as u64).min(self.len() - self.at).min(16 * 1024) as usize;
        if length == 0 {
            return Ok(0);
        }
        let (first, last) = (self.at / 512, (self.at + length as u64 - 1) / 512);
        let mut sectors = vec![0u8; ((last - first + 1) * 512) as usize];
        self.disk.read(self.span.first + first, &mut sectors).map_err(|e| io::Error::other(e.to_string()))?;
        let from = (self.at % 512) as usize;
        buf[..length].copy_from_slice(&sectors[from..from + length]);
        self.at += length as u64;
        Ok(length)
    }
}

impl<D: Sectors> Write for Window<'_, D> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let length = (buf.len() as u64).min(self.len() - self.at).min(16 * 1024) as usize;
        if length == 0 {
            return Ok(0);
        }
        let failed = |e: DiskError| io::Error::other(e.to_string());
        let (first, last) = (self.at / 512, (self.at + length as u64 - 1) / 512);
        let mut sectors = vec![0u8; ((last - first + 1) * 512) as usize];
        self.disk.read(self.span.first + first, &mut sectors).map_err(failed)?;
        let from = (self.at % 512) as usize;
        sectors[from..from + length].copy_from_slice(&buf[..length]);
        self.disk.write(self.span.first + first, &sectors).map_err(failed)?;
        self.at += length as u64;
        Ok(length)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<D: Sectors> Seek for Window<'_, D> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let to = match to {
            SeekFrom::Start(at) => at as i128,
            SeekFrom::Current(by) => self.at as i128 + by as i128,
            SeekFrom::End(by) => self.len() as i128 + by as i128,
        };
        self.at = u64::try_from(to).ok().filter(|&at| at <= self.len()).ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

/// The file system in `span`, as the `fatfs` crate reads it.
pub(crate) fn theirs<D: Sectors>(disk: &mut D, span: Span) -> FileSystem<Window<'_, D>> {
    FileSystem::new(Window::new(disk, span), FsOptions::new().update_accessed_date(false)).expect("fatfs reads it")
}

/// What the file of `path` holds, as the `fatfs` crate reads it.
pub(crate) fn read_theirs<D: Sectors>(disk: &mut D, span: Span, path: &str) -> Option<Vec<u8>> {
    let fs = FileSystem::new(Window::new(disk, span), FsOptions::new().update_accessed_date(false)).ok()?;
    let mut data = Vec::new();
    fs.root_dir().open_file(path).ok()?.read_to_end(&mut data).ok()?;
    Some(data)
}

/// The names in the directory `path`, as the `fatfs` crate reads them,
/// without the two every directory has.
fn names<D: Sectors>(disk: &mut D, span: Span, path: &str) -> Vec<String> {
    let fs = theirs(disk, span);
    let dir = if path.is_empty() { fs.root_dir() } else { fs.root_dir().open_dir(path).unwrap() };
    dir.iter().map(|e| e.unwrap().file_name()).filter(|n| n != "." && n != "..").collect()
}

/// A file system as another system's formatting leaves it, with `files`
/// in its first directory.
fn foreign<D: Sectors>(disk: &mut D, span: Span, kind: FatType, cluster: u32, files: &[Item]) {
    let options = FormatVolumeOptions::new()
        .fat_type(kind)
        .bytes_per_cluster(cluster)
        .volume_id(0xCAFE_F00D)
        .volume_label(*b"SYSTEM     ");
    fatfs::format_volume(Window::new(disk, span), options).unwrap();
    let fs = theirs(disk, span);
    for file in files {
        fs.root_dir().create_file(file.path).unwrap().write_all(file.data).unwrap();
    }
    fs.unmount().unwrap();
}

/// The bytes of the sectors `span` of `disk`.
fn image<D: Sectors>(disk: &mut D, span: Span) -> Vec<u8> {
    let mut bytes = vec![0u8; (span.sectors() * 512) as usize];
    for (i, piece) in bytes.chunks_mut(TRANSFER).enumerate() {
        disk.read(span.first + (i * TRANSFER / 512) as u64, piece).unwrap();
    }
    bytes
}

/// What the host's `fsck.vfat` finds wrong with the file system in
/// `span`, a line each; `None` where the host has none.
fn host_finds<D: Sectors>(disk: &mut D, span: Span) -> Option<Vec<String>> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let name = format!("veda-fat-{}-{}.img", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, image(disk, span)).unwrap();
    let output = Command::new("fsck.vfat").arg("-n").arg(&path).output();
    std::fs::remove_file(&path).unwrap();
    let output = output.ok()?;
    let said = String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr);
    // What it says of every file system: its version, that it changes
    // nothing, and how many files there are.
    let always = |line: &&str| {
        line.starts_with("fsck.fat ") || line.starts_with("Leaving filesystem") || line.contains(" files, ")
    };
    let found: Vec<String> = said.lines().filter(|l| !l.trim().is_empty() && !always(l)).map(String::from).collect();
    assert_eq!(output.status.success(), found.is_empty(), "{said}");
    Some(found)
}

/// Whether all `found` wrong with a file system is what a cut leaves:
/// clusters that are taken and unused, the count of free ones that they
/// make wrong, and a second table that is behind the first.
fn only_leftovers(found: &[String]) -> bool {
    found.iter().all(|line| {
        ["Reclaimed ", "Free cluster summary wrong", "  Auto-correcting", "FATs differ", "  Using first FAT"]
            .iter()
            .any(|allowed| line.starts_with(allowed))
    })
}

/// A disk that takes a write a sector at a time, forwards or backwards,
/// and no more than so many sectors.
struct Torn<'d, D: Sectors> {
    disk: &'d mut D,
    left: usize,
    backwards: bool,
    taken: usize,
}

impl<D: Sectors> Sectors for Torn<'_, D> {
    fn sector_size(&self) -> u32 {
        self.disk.sector_size()
    }

    fn sectors(&self) -> u64 {
        self.disk.sectors()
    }

    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), DiskError> {
        self.disk.read(lba, buf)
    }

    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), DiskError> {
        let mut sectors: Vec<(usize, &[u8])> = data.chunks(512).enumerate().collect();
        if self.backwards {
            sectors.reverse();
        }
        for (i, sector) in sectors {
            if self.left == 0 {
                return Err(DiskError::Io);
            }
            self.left -= 1;
            self.taken += 1;
            self.disk.write(lba + i as u64, sector)?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        self.disk.flush()
    }
}

#[test]
fn dates_are_the_calendars() {
    assert_eq!(calendar(1_797_033_600), [2026, 12, 12, 0, 0, 0]);
    assert_eq!(calendar(951_782_399), [2000, 2, 28, 23, 59, 59]);
    assert_eq!(calendar(951_782_400), [2000, 2, 29, 0, 0, 0]);
    assert_eq!(calendar(1_709_251_199), [2024, 2, 29, 23, 59, 59]);
    assert_eq!(calendar(1_709_251_200), [2024, 3, 1, 0, 0, 0]);
    // A clock that was never set, or is far off, gives a date FAT has.
    assert_eq!(calendar(0), [1980, 1, 1, 0, 0, 0]);
    assert_eq!(calendar(u64::MAX), [2107, 12, 31, 23, 59, 59]);
}

#[test]
fn names_are_short_where_they_can_be_and_long_where_they_must() {
    let when = Stamp { date: 1, time: 2 };
    let none = BTreeSet::new();
    let made = |name: &str, taken: &BTreeSet<[u8; 11]>| {
        let entries = entries_for(name, taken, ARCHIVE, 0x0012_3456, 789, when).unwrap();
        (entries.len(), entries.last().unwrap()[..11].to_vec())
    };
    // A name of the old kind is one entry.
    assert_eq!(made("LOADER.CFG", &none), (1, b"LOADER  CFG".to_vec()));
    assert_eq!(made("EFI", &none), (1, b"EFI        ".to_vec()));
    // One that differs from it only in its case keeps its case in a long
    // name, and is the same short name.
    assert_eq!(made("vedax64.efi", &none), (2, b"VEDAX64 EFI".to_vec()));
    assert_eq!(made("veda", &none), (2, b"VEDA       ".to_vec()));
    // One that does not fit gets a short name no other entry has.
    assert_eq!(made("add-to-grub.sh", &none), (3, b"ADD-TO~1SH ".to_vec()));
    let taken: BTreeSet<[u8; 11]> = [*b"ADD-TO~1SH ", *b"ADD-TO~2SH "].into();
    assert_eq!(made("add-to-grub.sh", &taken), (3, b"ADD-TO~3SH ".to_vec()));
    assert_eq!(made("a-name-of-twenty-six-chars", &none).0, 3);
    assert_eq!(made("a-name-of-twenty-seven-char", &none).0, 4);
    // Names Veda does not give: with characters some system refuses, with
    // nothing before the dot, with more than one dot.
    for name in ["", ".hidden", "a b", "a/b", "a\\b", "what?", "a.b.c", "caf\u{e9}"] {
        assert!(entries_for(name, &none, ARCHIVE, 0, 0, when).is_err(), "{name}");
    }

    // What was made reads back: the name in its case, and where the file
    // is.
    let mut directory = Vec::new();
    for name in ["LOADER.CFG", "vedax64.efi", "add-to-grub.sh", "a-name-of-twenty-six-chars"] {
        let taken = entries(&directory, true).0.into_iter().map(|e| e.short).collect();
        directory.extend(entries_for(name, &taken, ARCHIVE, 0x0012_3456, 789, when).unwrap().concat());
    }
    directory.extend([0u8; 64]);
    let (read, end) = entries(&directory, true);
    assert_eq!(end, 1 + 2 + 3 + 3);
    let long: Vec<Option<&str>> = read.iter().map(|e| e.long.as_deref()).collect();
    assert_eq!(long, [None, Some("vedax64.efi"), Some("add-to-grub.sh"), Some("a-name-of-twenty-six-chars")]);
    assert!(read.iter().all(|e| e.first == 0x0012_3456 && e.size == 789 && e.attributes == ARCHIVE));
    assert!(read[1].is_named("VEDAX64.EFI") && read[2].is_named("Add-To-Grub.SH") && read[2].is_named("add-to~1.sh"));
    // Where the table's cells are 16 bits, so is a file's first cluster.
    assert_eq!(entries(&directory, false).0[0].first, 0x3456);
    // A long name whose own entry is gone, or is another's, names nothing.
    directory[2 * SLOT] = FREED;
    directory[5 * SLOT + 1] ^= 1;
    let (read, _) = entries(&directory, true);
    assert_eq!(
        read.iter().map(|e| e.long.as_deref()).collect::<Vec<_>>(),
        [None, None, Some("a-name-of-twenty-six-chars")]
    );
}

#[test]
fn a_new_file_system_is_laid_out_as_others_expect() {
    const MIB: u64 = 2048;
    for (sectors, cluster) in
        [(64 * MIB, 512), (100 * MIB, 512), (260 * MIB, 512), (261 * MIB, 4096), (2048 * MIB, 4096)]
    {
        let g = Geometry::fresh(sectors, 512, 7).unwrap();
        assert_eq!(g.cluster, cluster, "{sectors}");
        assert!(g.clusters >= 65_525, "FAT32 by its count of clusters");
        assert!(g.data.is_multiple_of(g.cluster) && g.reserved >= 32, "{sectors}: clusters begin on their own size");
        // Every cluster has its cell, and no sector of the table is spare.
        let cells = u64::from(g.clusters + 2) * 4;
        assert!(cells <= g.table_bytes && cells > g.table_bytes - 2 * 512, "{sectors}");
        assert!(g.data + u64::from(g.clusters) * g.cluster <= sectors * 512);
        assert!(sectors * 512 - (g.data + u64::from(g.clusters) * g.cluster) < g.cluster, "{sectors}: no room is lost");
        // What is written of it reads back as the same.
        let first = g.boot_sector(b"VEDA       ", 2048);
        assert_eq!(Geometry::parse(&first, 512, sectors * 512).unwrap(), g);
    }
    assert!(matches!(Geometry::fresh(32 * MIB, 512, 7), Err(FatError::NotFat(_))));
    assert!(matches!(Geometry::fresh(1 << 32, 512, 7), Err(FatError::NotFat(_))));
    assert!(matches!(Geometry::fresh(64 * MIB, 520, 7), Err(FatError::NotFat(_))));
    // Sectors of 4096 bytes: a cluster is one at least.
    assert_eq!(Geometry::fresh(64 * 256, 4096, 7).unwrap_err(), not_fat("the partition is too small for FAT32"));
    assert_eq!(Geometry::fresh(300 * 256, 4096, 7).unwrap().cluster, 4096);
}

#[test]
fn a_system_partition_is_made_and_reads_back() {
    // A partition of 600 MiB in the middle of a larger disk, over what
    // an older system left there.
    let mut disk = Sparse::new(512, 4 << 21);
    let span = Span { first: 2048, last: 2048 + 600 * 2048 - 1 };
    for lba in (span.first..span.last).step_by(997) {
        disk.write(lba, &[0xEE; 512]).unwrap();
    }
    disk.forget();
    let (kernel, image) = (bytes(482_133, 1), bytes(40 * 1024 * 1024 + 17, 2));
    let items = [
        Item { path: "VEDA/KERNEL.ELF", data: &kernel },
        Item { path: "VEDA/INITRD.IMG", data: &image },
        Item { path: "VEDA/BOOT.CFG", data: b"cmdline=home=1\n" },
    ];
    set_time(1_797_033_600);
    let mut told = Vec::new();
    make(&mut disk, span, "Veda", 0x1234_ABCD, &items, &mut |done| {
        told.push(done);
        true
    })
    .unwrap();
    // Told of the bytes as they went, up to all of them.
    assert!(told.is_sorted());
    assert_eq!(told.last(), Some(&((kernel.len() + image.len() + 15) as u64)));
    // Not a sector outside the partition was written.
    assert!(disk.written().iter().all(|w| w.first >= span.first && w.last <= span.last));

    check(&mut disk, span, &items, &mut go).unwrap();
    assert_eq!(id(&mut disk, span).unwrap(), 0x1234_ABCD);
    assert!(holds(&mut disk, span, "veda/kernel.elf").unwrap(), "names match whatever their case");
    assert!(!holds(&mut disk, span, "VEDA/OTHER").unwrap());
    assert!(!holds(&mut disk, span, "VEDA").unwrap(), "a directory is no file");
    assert_eq!(read(&mut disk, span, "VEDA/BOOT.CFG", 100).unwrap().as_deref(), Some(&b"cmdline=home=1\n"[..]));
    assert_eq!(read(&mut disk, span, "VEDA/KERNEL.ELF", 100).unwrap(), None, "larger than was asked for");
    assert_eq!(free(&mut disk, span).unwrap() % 4096, 0);

    // Another hand's code reads it as FAT32, named, dated, and holding
    // those files and nothing else.
    for item in &items {
        assert!(read_theirs(&mut disk, span, item.path).as_deref() == Some(item.data), "{}", item.path);
    }
    assert_eq!(names(&mut disk, span, ""), ["VEDA"]);
    assert_eq!(names(&mut disk, span, "VEDA"), ["KERNEL.ELF", "INITRD.IMG", "BOOT.CFG"]);
    let fs = theirs(&mut disk, span);
    assert_eq!((fs.fat_type(), fs.volume_label().as_str(), fs.volume_id()), (FatType::Fat32, "VEDA", 0x1234_ABCD));
    let stats = fs.stats().unwrap();
    let taken = 1 + 1 + [kernel.len(), image.len(), 15].iter().map(|n| n.div_ceil(4096) as u32).sum::<u32>();
    assert_eq!((stats.cluster_size(), stats.total_clusters() - stats.free_clusters()), (4096, taken));
    let entry = fs.root_dir().open_dir("VEDA").unwrap().iter().flatten().find(|e| e.file_name() == "KERNEL.ELF");
    let modified = entry.unwrap().modified();
    assert_eq!((modified.date.year, modified.date.month, modified.date.day), (2026, 12, 12));
}

#[test]
fn the_hosts_check_finds_nothing_wrong_with_a_new_file_system() {
    let (loader, text) = (bytes(180_000, 5), bytes(700, 6));
    let items = [
        Item { path: "EFI/veda/vedax64.efi", data: &loader },
        Item { path: "EFI/BOOT/BOOTX64.EFI", data: &loader },
        Item { path: "EFI/veda/grub.cfg", data: &text },
        Item { path: "EFI/veda/add-to-grub.sh", data: &text },
        Item { path: "EFI/veda/README.TXT", data: &text },
        Item { path: "EFI/veda/LOADER.CFG", data: b"system=1\n" },
        Item { path: "EMPTY", data: b"" },
    ];
    // Clusters of 512 bytes, and of 4096.
    for megabytes in [100, 270] {
        let mut disk = Sparse::new(512, (megabytes + 2) * 2048);
        let span = Span { first: 2048, last: 2048 + megabytes * 2048 - 1 };
        make(&mut disk, span, "EFI", 0xA1B2_C3D4, &items, &mut go).unwrap();
        check(&mut disk, span, &items, &mut go).unwrap();
        for item in &items {
            assert!(read_theirs(&mut disk, span, item.path).as_deref() == Some(item.data), "{}", item.path);
        }
        assert_eq!(names(&mut disk, span, ""), ["EFI", "EMPTY"]);
        assert_eq!(names(&mut disk, span, "EFI"), ["veda", "BOOT"]);
        let ours = ["vedax64.efi", "grub.cfg", "add-to-grub.sh", "README.TXT", "LOADER.CFG"];
        assert_eq!(names(&mut disk, span, "EFI/veda"), ours);
        match host_finds(&mut disk, span) {
            Some(found) => assert_eq!(found, [""; 0], "{megabytes} MiB"),
            None => eprintln!("the host has no fsck.vfat: not checked with it"),
        }
    }
}

#[test]
fn what_reads_back_wrong_is_found() {
    let mut disk = Memory::new(512, 80 * 2048);
    let span = Span { first: 2048, last: 70 * 2048 - 1 };
    let data = bytes(3 * 1024 * 1024, 7);
    let items = [Item { path: "VEDA/INITRD.IMG", data: &data }];
    make(&mut disk, span, "VEDA", 1, &items, &mut go).unwrap();
    check(&mut disk, span, &items, &mut go).unwrap();

    // One bit of the file changes on the disk.
    let at = disk.bytes.windows(64).position(|w| w == &data[1_000_000..1_000_064]).unwrap();
    disk.bytes[at + 9] ^= 0x10;
    assert_eq!(check(&mut disk, span, &items, &mut go), Err(FatError::Differs("VEDA/INITRD.IMG".into())));
    disk.bytes[at + 9] ^= 0x10;

    // A file that is longer or shorter than what was written, or absent,
    // or a directory.
    let longer = [Item { path: "VEDA/INITRD.IMG", data: &data[..data.len() - 1] }];
    assert!(matches!(check(&mut disk, span, &longer, &mut go), Err(FatError::Differs(_))));
    let mut more = data.clone();
    more.push(0);
    let shorter = [Item { path: "VEDA/INITRD.IMG", data: &more }];
    assert!(matches!(check(&mut disk, span, &shorter, &mut go), Err(FatError::Differs(_))));
    let absent = [Item { path: "VEDA/KERNEL.ELF", data: b"x" }];
    assert!(matches!(check(&mut disk, span, &absent, &mut go), Err(FatError::Differs(_))));
    assert!(matches!(check(&mut disk, span, &[Item { path: "VEDA", data: b"" }], &mut go), Err(FatError::Differs(_))));

    // A caller that says stop is obeyed, writing and reading.
    assert_eq!(check(&mut disk, span, &items, &mut |done| done < 2 << 20), Err(FatError::Stopped));
    assert_eq!(make(&mut disk, span, "VEDA", 1, &items, &mut |_| false), Err(FatError::Stopped));
    // And what was being made is no file system.
    assert!(matches!(free(&mut disk, span), Err(FatError::NotFat(_))));
}

/// An EFI system partition as other systems leave one: of `megabytes`,
/// FAT16 or FAT32, with a loader of Windows' and one of a Linux in
/// directories whose names are in their own case. Gives their files.
fn others<D: Sectors>(disk: &mut D, span: Span, kind: FatType, cluster: u32) -> Vec<(&'static str, Vec<u8>)> {
    let files = vec![
        ("EFI/Microsoft/Boot/bootmgfw.efi", bytes(90_000, 3)),
        ("EFI/ubuntu/grubx64.efi", bytes(70_000, 4)),
        ("EFI/Boot/bootx64.efi", bytes(90_000, 3)),
        ("EFI/ubuntu/grub.cfg", bytes(300, 9)),
    ];
    foreign(disk, span, kind, cluster, &[]);
    let fs = theirs(disk, span);
    for (path, data) in &files {
        let (directory, _) = path.rsplit_once('/').unwrap();
        let mut made = fs.root_dir();
        for part in directory.split('/') {
            made = made.create_dir(part).unwrap();
        }
        fs.root_dir().create_file(path).unwrap().write_all(data).unwrap();
    }
    fs.unmount().unwrap();
    files
}

#[test]
fn files_go_beside_what_an_existing_partition_holds() {
    for (kind, megabytes, cluster) in
        [(FatType::Fat32, 100, 512), (FatType::Fat16, 64, 2048), (FatType::Fat32, 300, 4096)]
    {
        let mut disk = Sparse::new(512, (megabytes + 2) * 2048);
        let span = Span { first: 2048, last: 2048 + megabytes * 2048 - 1 };
        let files = others(&mut disk, span, kind, cluster);
        let intact = |disk: &mut Sparse| {
            for (path, data) in &files {
                assert!(read_theirs(disk, span, path).as_ref() == Some(data), "{path}");
            }
        };
        let free_before = free(&mut disk, span).unwrap();
        let first_sector = image(&mut disk, Span { first: span.first, last: span.first });

        let (loader, newer, text) = (bytes(180_000, 5), bytes(190_001, 6), bytes(700, 8));
        let ours = [
            Item { path: "EFI/veda/vedax64.efi", data: &loader },
            Item { path: "EFI/veda/grub.cfg", data: &text },
            Item { path: "EFI/veda/add-to-grub.sh", data: &text },
            Item { path: "EFI/veda/LOADER.CFG", data: b"system=1\n" },
        ];
        add(&mut disk, span, &ours, &mut go).unwrap();
        check(&mut disk, span, &ours, &mut go).unwrap();
        intact(&mut disk);
        for item in &ours {
            assert!(read_theirs(&mut disk, span, item.path).as_deref() == Some(item.data), "{}", item.path);
        }
        // The directory that was there took the new one: no second `EFI`.
        assert_eq!(names(&mut disk, span, ""), ["EFI"]);
        assert_eq!(names(&mut disk, span, "EFI"), ["Microsoft", "ubuntu", "Boot", "veda"]);
        assert_eq!(names(&mut disk, span, "EFI/veda"), ["vedax64.efi", "grub.cfg", "add-to-grub.sh", "LOADER.CFG"]);
        assert!(holds(&mut disk, span, "EFI/BOOT/BOOTX64.EFI").unwrap());
        let taken = free_before - free(&mut disk, span).unwrap();
        let cluster = u64::from(cluster);
        let expected: u64 = ours.iter().map(|i| (i.data.len() as u64).div_ceil(cluster)).sum::<u64>() + 1;
        assert_eq!(taken, expected * cluster, "the files' clusters, and one for their directory");
        assert_eq!(id(&mut disk, span).unwrap(), 0xCAFE_F00D, "the file system is the one that was there");
        assert_eq!(theirs(&mut disk, span).stats().unwrap().free_clusters() as u64 * cluster, free_before - taken);

        // A newer loader takes the older one's place, and the older one's
        // room is free again.
        let again = [Item { path: "EFI/veda/vedax64.efi", data: &newer }, ours[3]];
        add(&mut disk, span, &again, &mut go).unwrap();
        check(&mut disk, span, &again, &mut go).unwrap();
        check(&mut disk, span, &ours[1..], &mut go).unwrap();
        intact(&mut disk);
        assert_eq!(names(&mut disk, span, "EFI/veda"), ["vedax64.efi", "grub.cfg", "add-to-grub.sh", "LOADER.CFG"]);
        let grown = (newer.len() as u64).div_ceil(cluster) - (loader.len() as u64).div_ceil(cluster);
        assert_eq!(free(&mut disk, span).unwrap(), free_before - taken - grown * cluster);
        // What is there already is not written again: not a sector is.
        disk.forget();
        add(&mut disk, span, &again, &mut go).unwrap();
        assert_eq!(disk.written(), []);
        // Nor was the file system's first sector ever.
        assert!(image(&mut disk, Span { first: span.first, last: span.first }) == first_sector);
    }
}

/// The directories and names of a first installation, and of the one
/// after it.
fn loaders<'a>(loader: &'a [u8], text: &'a [u8]) -> [Item<'a>; 5] {
    [
        Item { path: "EFI/veda/vedax64.efi", data: loader },
        Item { path: "EFI/BOOT/BOOTX64.EFI", data: loader },
        Item { path: "EFI/veda/grub.cfg", data: text },
        Item { path: "EFI/veda/add-to-grub.sh", data: text },
        Item { path: "EFI/veda/LOADER.CFG", data: b"system=1\n" },
    ]
}

/// Adds `new` to the file system of `before` with the power going after
/// every count of sectors written, torn forwards and backwards; `old` is
/// what the files of the same paths held, if they were there.
fn cut_everywhere(before: &Sparse, span: Span, others: &[(&str, Vec<u8>)], old: Option<&[Item]>, new: &[Item]) {
    let clean = host_finds(&mut before.clone(), span);
    if let Some(found) = &clean {
        assert_eq!(found, &[""; 0], "the file system the test begins with");
    }
    let mut cuts = 0;
    for backwards in [false, true] {
        for left in 0.. {
            let mut disk = before.clone();
            let mut torn = Torn { disk: &mut disk, left, backwards, taken: 0 };
            let added = add(&mut torn, span, new, &mut go);
            let when = format!("after {left} sectors{}", if backwards { ", backwards" } else { "" });
            if added.is_ok() {
                assert!(left > 20, "{when}: it wrote something");
                check(&mut disk, span, new, &mut go).unwrap();
                break;
            }
            assert_eq!(added, Err(FatError::Disk("the disk did not read or write".into())), "{when}");
            cuts += 1;

            // Other systems' files are what they were, and the file system
            // is sound: to this code, to another hand's, to the host's.
            for (path, data) in others {
                assert!(read_theirs(&mut disk, span, path).as_ref() == Some(data), "{when}: {path}");
            }
            free(&mut disk, span).unwrap_or_else(|e| panic!("{when}: {e}"));
            if clean.is_some() && (left % 7 == 0 || left < 40) {
                let found = host_finds(&mut disk, span).unwrap();
                assert!(only_leftovers(&found), "{when}: {found:#?}");
            }
            // Each of Veda's files is whole: the old one, the new one, or
            // not there yet if it never was.
            for (i, item) in new.iter().enumerate() {
                let there = read_theirs(&mut disk, span, item.path);
                let was = old.map(|old| old[i].data);
                assert!(
                    there.as_deref() == Some(item.data) || there.as_deref() == was,
                    "{when}: {} is neither what it was nor what it is to be",
                    item.path
                );
            }

            // Begun again, it is done; and nothing but unused clusters
            // tells of the cut.
            add(&mut disk, span, new, &mut go).unwrap_or_else(|e| panic!("{when}, again: {e}"));
            check(&mut disk, span, new, &mut go).unwrap_or_else(|e| panic!("{when}, again: {e}"));
            for (path, data) in others {
                assert!(read_theirs(&mut disk, span, path).as_ref() == Some(data), "{when}, again: {path}");
            }
            for item in new {
                assert!(read_theirs(&mut disk, span, item.path).as_deref() == Some(item.data), "{when}, again");
            }
            if clean.is_some() && left % 11 == 0 {
                let found = host_finds(&mut disk, span).unwrap();
                assert!(only_leftovers(&found), "{when}, again: {found:#?}");
            }
        }
    }
    assert!(cuts > 100, "{cuts} cuts");
}

#[test]
fn the_power_may_go_at_any_sector_of_a_first_installation() {
    let (loader, text) = (bytes(9_000, 5), bytes(700, 8));
    for (kind, megabytes, cluster) in [(FatType::Fat16, 16, 512), (FatType::Fat32, 40, 512), (FatType::Fat16, 64, 2048)]
    {
        let mut disk = Sparse::new(512, (megabytes + 2) * 2048);
        let span = Span { first: 2048, last: 2048 + megabytes * 2048 - 1 };
        // Their files in directories this code made: the host's check
        // finds fault with the directories `fatfs` makes.
        foreign(&mut disk, span, kind, cluster, &[]);
        let theirs =
            [("EFI/Microsoft/Boot/bootmgfw.efi", bytes(20_000, 3)), ("EFI/ubuntu/grubx64.efi", bytes(9_000, 4))];
        let items: Vec<Item> = theirs.iter().map(|(path, data)| Item { path, data }).collect();
        add(&mut disk, span, &items, &mut go).unwrap();
        cut_everywhere(&disk, span, &theirs, None, &loaders(&loader, &text));
    }
}

#[test]
fn the_power_may_go_at_any_sector_of_a_later_installation() {
    let (loader, text) = (bytes(9_000, 5), bytes(700, 8));
    let (newer, new_text) = (bytes(11_000, 6), bytes(900, 7));
    for (kind, megabytes, cluster) in [(FatType::Fat16, 16, 512), (FatType::Fat32, 40, 512)] {
        let mut disk = Sparse::new(512, (megabytes + 2) * 2048);
        let span = Span { first: 2048, last: 2048 + megabytes * 2048 - 1 };
        foreign(&mut disk, span, kind, cluster, &[]);
        let theirs =
            [("EFI/Microsoft/Boot/bootmgfw.efi", bytes(20_000, 3)), ("EFI/ubuntu/grubx64.efi", bytes(9_000, 4))];
        let items: Vec<Item> = theirs.iter().map(|(path, data)| Item { path, data }).collect();
        add(&mut disk, span, &items, &mut go).unwrap();
        let old = loaders(&loader, &text);
        add(&mut disk, span, &old, &mut go).unwrap();
        // A newer loader and texts, and a configuration that is the same.
        cut_everywhere(&disk, span, &theirs, Some(&old), &loaders(&newer, &new_text));
    }
}

#[test]
fn a_directory_takes_a_new_entry_wherever_it_has_room() {
    // A directory of one cluster of 512 bytes: sixteen entries, two of
    // them its own.
    let megabytes = 40;
    let span = Span { first: 2048, last: 2048 + megabytes * 2048 - 1 };
    let mut disk = Sparse::new(512, (megabytes + 2) * 2048);
    foreign(&mut disk, span, FatType::Fat32, 512, &[]);
    let start = [Item { path: "EFI/veda/A.TXT", data: b"a" }];
    add(&mut disk, span, &start, &mut go).unwrap();
    let named: Vec<String> = (0..40).map(|i| format!("EFI/veda/file-number-{i}.txt")).collect();
    let mut expected = vec!["A.TXT".to_string()];
    for (i, path) in named.iter().enumerate() {
        // Three entries each: they do not fit the sectors' ends, and the
        // directory grows a cluster at a time.
        let data = bytes(100 + i, i as u32);
        add(&mut disk, span, &[Item { path, data: &data }], &mut go).unwrap();
        expected.push(path.rsplit_once('/').unwrap().1.to_string());
        assert_eq!(names(&mut disk, span, "EFI/veda"), expected, "after {path}");
        assert!(read_theirs(&mut disk, span, path).as_deref() == Some(&data[..]));
    }
    if let Some(found) = host_finds(&mut disk, span) {
        assert_eq!(found, [""; 0]);
    }
    // Entries another system freed are taken again, where they are side
    // by side in a sector; the directory grows no more for them.
    let free_before = free(&mut disk, span).unwrap();
    {
        let fs = theirs(&mut disk, span);
        for path in &named[3..9] {
            fs.root_dir().remove(path).unwrap();
            expected.retain(|name| !path.ends_with(name.as_str()));
        }
        fs.unmount().unwrap();
    }
    let freed = free(&mut disk, span).unwrap() - free_before;
    assert_eq!(freed, 6 * 512);
    for name in ["ONE.TXT", "two.txt", "a-third-file.txt"] {
        add(&mut disk, span, &[Item { path: &format!("EFI/veda/{name}"), data: b"x" }], &mut go).unwrap();
    }
    assert_eq!(free(&mut disk, span).unwrap(), free_before + freed - 3 * 512);
    let now = names(&mut disk, span, "EFI/veda");
    assert_eq!(now.len(), expected.len() + 3);
    assert_eq!(&now[..4], ["A.TXT", "file-number-0.txt", "file-number-1.txt", "file-number-2.txt"]);
    assert!(
        now[4..].iter().take(3).all(|n| ["ONE.TXT", "two.txt", "a-third-file.txt"].contains(&n.as_str())),
        "{now:?}"
    );
    if let Some(found) = host_finds(&mut disk, span) {
        assert_eq!(found, [""; 0]);
    }

    // The power may go at any sector while a directory grows.
    let fresh = {
        let mut disk = Sparse::new(512, (megabytes + 2) * 2048);
        foreign(&mut disk, span, FatType::Fat32, 512, &[]);
        let filler: Vec<String> = (0..4).map(|i| format!("EFI/veda/file-number-{i}.txt")).collect();
        for path in &filler {
            add(&mut disk, span, &[Item { path, data: b"filler" }], &mut go).unwrap();
        }
        disk
    };
    let more: Vec<String> = (0..12).map(|i| format!("EFI/veda/another-file-{i}.txt")).collect();
    let data = bytes(3_000, 77);
    let new: Vec<Item> = more.iter().map(|path| Item { path, data: &data }).collect();
    cut_everywhere(&fresh, span, &[], None, &new);
}

#[test]
fn what_is_beyond_a_directorys_end_is_not_taken_for_entries() {
    // A first directory whose sectors after its end hold what an older
    // file system left: not zeros.
    let mut disk = Memory::new(512, 20 * 2048);
    let span = Span { first: 0, last: 16 * 2048 - 1 };
    let theirs = [Item { path: "FIRST.BIN", data: b"first" }];
    foreign(&mut disk, span, FatType::Fat16, 2048, &theirs);
    let fat = Fat::open(&mut disk, span).unwrap();
    let Root::Fixed { at, bytes: length } = fat.g.root else { panic!("FAT16 keeps its first directory apart") };
    let (at, length) = (at as usize, length as usize);
    // After the label and the one file: the rest of the sector but the
    // entry that ends the directory, and all the sectors after it.
    let end = entries(&disk.bytes[at..at + length], false).1;
    assert!((2..8).contains(&end), "{end}");
    disk.bytes[at + (end + 1) * SLOT..at + length].fill(0x41);
    // Eleven files of three entries: across the first sector's end, where
    // the entries between are passed over, and across the next one's.
    let paths: Vec<String> = (0..11).map(|i| format!("a-long-name-{i}.txt")).collect();
    let mut expected = vec!["FIRST.BIN".to_string()];
    for path in &paths {
        add(&mut disk, span, &[Item { path, data: b"new" }], &mut go).unwrap();
        expected.push(path.clone());
        assert_eq!(names(&mut disk, span, ""), expected, "after {path}");
    }
    // (The host's check is not asked: it reads on past a directory's
    // end, and finds fault with what this file system had there before.)
    assert!(read_theirs(&mut disk, span, "FIRST.BIN").as_deref() == Some(&b"first"[..]));
    free(&mut disk, span).unwrap();
}

#[test]
fn a_first_directory_that_is_full_takes_no_more() {
    let mut disk = Memory::new(512, 20 * 2048);
    let span = Span { first: 0, last: 16 * 2048 - 1 };
    foreign(&mut disk, span, FatType::Fat16, 2048, &[]);
    let fs = theirs(&mut disk, span);
    let mut made = 0;
    while fs.root_dir().create_file(&format!("F{made}.BIN")).is_ok() {
        made += 1;
    }
    fs.unmount().unwrap();
    assert!(made >= 200, "{made}");
    let before = disk.bytes.clone();
    let refused = add(&mut disk, span, &[Item { path: "EFI/veda/LOADER.CFG", data: b"x" }], &mut go);
    assert_eq!(refused, Err(not_fat("its first directory is full")));
    assert!(disk.bytes == before, "refused before a byte is written");
    // Where there is a directory for it, the file goes.
    let fs = theirs(&mut disk, span);
    fs.root_dir().remove("F7.BIN").unwrap();
    fs.root_dir().create_dir("EFI").unwrap();
    fs.unmount().unwrap();
    add(&mut disk, span, &[Item { path: "EFI/veda/LOADER.CFG", data: b"x" }], &mut go).unwrap();
    assert_eq!(read_theirs(&mut disk, span, "EFI/veda/LOADER.CFG").as_deref(), Some(&b"x"[..]));
    assert_eq!(theirs(&mut disk, span).root_dir().iter().count(), made);
}

#[test]
fn a_partition_without_room_or_without_fat_is_refused_untouched() {
    let mut disk = Memory::new(512, 40 * 2048);
    let span = Span { first: 2048, last: 2048 + 36 * 2048 - 1 };
    let filler = bytes(33 * 1024 * 1024, 8);
    make(&mut disk, span, "FULL", 2, &[Item { path: "FILLER.BIN", data: &filler }], &mut go).unwrap();
    let before = disk.bytes.clone();
    let loader = bytes(3 * 1024 * 1024, 9);
    let ours = [Item { path: "EFI/veda/vedax64.efi", data: &loader }];
    assert!(matches!(add(&mut disk, span, &ours, &mut go), Err(FatError::Full { .. })));
    assert!(disk.bytes == before, "a full partition is not written to");
    let both = [Item { path: "FILLER.BIN", data: &filler }, ours[0]];
    assert!(matches!(make(&mut disk, span, "FULL", 2, &both, &mut go), Err(FatError::Full { .. })));
    assert!(disk.bytes == before, "nor is one made that would not hold its files");

    // Not FAT at all: zeros, and another file system's first sector.
    let mut disk = Memory::new(512, 40 * 2048);
    assert!(matches!(free(&mut disk, span), Err(FatError::NotFat(_))));
    disk.bytes[2048 * 512 + 3..][..8].copy_from_slice(b"NTFS    ");
    disk.bytes[2048 * 512 + 510..][..2].copy_from_slice(&[0x55, 0xAA]);
    let before = disk.bytes.clone();
    assert!(matches!(add(&mut disk, span, &ours, &mut go), Err(FatError::NotFat(_))));
    assert!(matches!(check(&mut disk, span, &ours, &mut go), Err(FatError::NotFat(_))));
    assert!(matches!(holds(&mut disk, span, "EFI"), Err(FatError::NotFat(_))));
    assert!(matches!(id(&mut disk, span), Err(FatError::NotFat(_))));
    assert!(disk.bytes == before);

    // FAT12, which a partition of a few megabytes has.
    let mut disk = Memory::new(512, 8 * 2048);
    let small = Span { first: 0, last: 4 * 2048 - 1 };
    foreign(&mut disk, small, FatType::Fat12, 2048, &[]);
    let before = disk.bytes.clone();
    let refused = add(&mut disk, small, &[Item { path: "A.TXT", data: b"a" }], &mut go);
    assert_eq!(refused, Err(not_fat("it is FAT12, which Veda does not write to")));
    assert!(disk.bytes == before);

    // A partition that is not on the disk.
    let beyond = Span { first: 0, last: 8 * 2048 };
    assert!(matches!(free(&mut disk, beyond), Err(FatError::NotFat(_))));
    assert!(matches!(make(&mut disk, beyond, "A", 1, &[], &mut go), Err(FatError::NotFat(_))));
}

#[test]
fn a_file_system_with_faults_is_not_written_to() {
    let mut whole = Memory::new(512, 20 * 2048);
    let span = Span { first: 0, last: 16 * 2048 - 1 };
    let (first, second) = (bytes(9_000, 1), bytes(9_000, 2));
    foreign(
        &mut whole,
        span,
        FatType::Fat16,
        2048,
        &[Item { path: "ONE.BIN", data: &first }, Item { path: "TWO.BIN", data: &second }],
    );
    let (tables, table_bytes, second_entry) = {
        let mut fat = Fat::open(&mut whole, span).unwrap();
        let Root::Fixed { at, .. } = fat.g.root else { panic!("FAT16 keeps its first directory apart") };
        let two = fat.lookup("TWO.BIN").unwrap().unwrap();
        assert_eq!((fat.lookup("ONE.BIN").unwrap().unwrap().first, two.first), (2, 7));
        (fat.g.tables as usize, fat.g.table_bytes as usize, at as usize + two.slot * SLOT)
    };
    // The files' clusters: 2 to 6, and 7 to 11.
    let cell = |disk: &mut Memory, cluster: usize, value: u16| {
        for table in [tables, tables + table_bytes] {
            disk.bytes[table + 2 * cluster..][..2].copy_from_slice(&value.to_le_bytes());
        }
    };
    let ours = [Item { path: "EFI/veda/LOADER.CFG", data: b"system=1\n" }];
    type Fault<'a> = (&'a str, &'a dyn Fn(&mut Memory));
    let faults: [Fault; 6] = [
        ("two files share clusters", &|d| cell(d, 3, 8)),
        ("a file's clusters lead into free space", &|d| cell(d, 4, 0)),
        ("a file's clusters lead into free space", &|d| cell(d, 3, 100)),
        ("a file's clusters lead out of the file system", &|d| cell(d, 3, 0xFFF7)),
        ("a file's clusters lead out of the file system", &|d| cell(d, 3, 1)),
        // The second file begins where the first does.
        ("two files share clusters", &|d| d.bytes[second_entry + 26] = 2),
    ];
    for (why, fault) in faults {
        let mut disk = whole.clone();
        fault(&mut disk);
        let before = disk.bytes.clone();
        assert_eq!(add(&mut disk, span, &ours, &mut go), Err(faulty(why)));
        assert_eq!(free(&mut disk, span), Err(faulty(why)));
        assert!(disk.bytes == before, "{why}: not a byte is written");
    }
    // A ring: the first file's last cluster leads to its first.
    let mut disk = whole.clone();
    cell(&mut disk, 6, 2);
    assert!(matches!(add(&mut disk, span, &ours, &mut go), Err(FatError::Faulty(_))));

    // A cluster that only the second table has taken is not given to a
    // file: the first table rules, and the second is heeded.
    let mut disk = whole.clone();
    disk.bytes[tables + table_bytes + 2 * 12..][..2].copy_from_slice(&0xFFFFu16.to_le_bytes());
    let free_before = free(&mut disk, span).unwrap();
    assert_eq!(free(&mut whole.clone(), span).unwrap() - free_before, 2048);
    add(&mut disk, span, &ours, &mut go).unwrap();
    let fat = Fat::open(&mut disk, span).unwrap();
    assert_eq!((fat.cell(12), fat.cell(13), fat.cell(14)), (0, 0xFFFF, 0xFFFF), "the directory and the file, after it");
    // Where a path leads through a file, or to a directory, nothing is
    // written either.
    for path in ["ONE.BIN/LOADER.CFG", "one.bin/veda/LOADER.CFG"] {
        let mut disk = whole.clone();
        let refused = add(&mut disk, span, &[Item { path, data: b"x" }], &mut go);
        assert_eq!(refused, Err(FatError::Faulty(format!("{path} is in what is not a directory"))));
        assert!(disk.bytes == whole.bytes);
    }
    let mut disk = whole.clone();
    add(&mut disk, span, &ours, &mut go).unwrap();
    let before = disk.bytes.clone();
    let refused = add(&mut disk, span, &[Item { path: "EFI/veda", data: b"x" }], &mut go);
    assert_eq!(refused, Err(FatError::Faulty("EFI/veda is a directory".into())));
    assert!(disk.bytes == before);
}

#[test]
fn a_disk_that_fails_is_an_error_not_a_panic() {
    let data = bytes(4 * 1024 * 1024, 10);
    let items = [Item { path: "VEDA/INITRD.IMG", data: &data }];
    let span = Span { first: 2048, last: 2048 + 64 * 2048 - 1 };
    // The power goes after every number of writes there may be; until
    // the last of them, what is being made is no file system.
    let mut whole = Memory::new(512, 70 * 2048);
    make(&mut whole, span, "VEDA", 3, &items, &mut go).unwrap();
    let writes = whole.writes.len();
    for left in (0..writes).step_by((writes / 40).max(1)).chain([writes - 1]) {
        let mut disk = Memory::new(512, 70 * 2048);
        disk.bytes.fill(0x5A);
        disk.writes_left = Some(left);
        assert!(matches!(make(&mut disk, span, "VEDA", 3, &items, &mut go), Err(FatError::Disk(_))), "{left}");
        disk.writes_left = None;
        assert!(matches!(free(&mut disk, span), Err(FatError::NotFat(_))), "after {left} writes");
    }
}

#[test]
fn nothing_a_partition_holds_makes_this_code_panic() {
    // A small FAT16 file system with a directory and files; then every
    // byte of its first sector, and the first of its table, of its first
    // directory and of the other, changed, one at a time.
    let mut whole = Memory::new(512, 6 * 2048);
    let span = Span { first: 0, last: 5 * 2048 - 1 };
    foreign(&mut whole, span, FatType::Fat16, 512, &[Item { path: "ONE.BIN", data: &bytes(3_000, 1) }]);
    let ours = [
        Item { path: "EFI/veda/vedax64.efi", data: &bytes(2_000, 2) },
        Item { path: "EFI/veda/LOADER.CFG", data: b"s" },
    ];
    add(&mut whole, span, &ours, &mut go).unwrap();
    let (tables, root, folder) = {
        let mut fat = Fat::open(&mut whole, span).unwrap();
        let Root::Fixed { at, .. } = fat.g.root else { panic!("FAT16 keeps its first directory apart") };
        let efi = fat.lookup("EFI/veda").unwrap().unwrap();
        (fat.g.tables as usize, at as usize, fat.g.at(efi.first) as usize)
    };
    let newer =
        [Item { path: "EFI/veda/vedax64.efi", data: &bytes(2_500, 3) }, Item { path: "EFI/other/NEW.TXT", data: b"n" }];
    let places = (0..512).chain(tables..tables + 96).chain(root..root + 128).chain(folder..folder + 192);
    let mut refused = 0;
    for at in places {
        for bit in [0x01, 0x10, 0x80] {
            let mut disk = whole.clone();
            disk.bytes[at] ^= bit;
            let _ = free(&mut disk, span);
            let _ = id(&mut disk, span);
            let _ = holds(&mut disk, span, "EFI/veda/vedax64.efi");
            let _ = read(&mut disk, span, "EFI/veda/vedax64.efi", 1 << 20);
            let _ = check(&mut disk, span, &ours, &mut go);
            match add(&mut disk, span, &newer, &mut go) {
                // What it took for sound, it left sound.
                Ok(()) => {
                    check(&mut disk, span, &newer, &mut go).unwrap_or_else(|e| panic!("byte {at}: {e}"));
                    free(&mut disk, span).unwrap_or_else(|e| panic!("byte {at}: {e}"));
                }
                Err(_) => refused += 1,
            }
        }
    }
    assert!(refused > 100, "{refused}");
    // And a partition of noise.
    let mut noise = Memory::new(512, 6 * 2048);
    noise.bytes = bytes(6 * 2048 * 512, 99);
    noise.bytes[510..512].copy_from_slice(&[0x55, 0xAA]);
    for sector_bytes in [512u16, 1024, 4096] {
        noise.bytes[11..13].copy_from_slice(&sector_bytes.to_le_bytes());
        for per_cluster in [1u8, 2, 8, 64] {
            noise.bytes[13] = per_cluster;
            let _ = free(&mut noise, span);
            let _ = add(&mut noise, span, &newer, &mut go);
        }
    }
}
